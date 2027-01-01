//! The few HTTP requests eSCL needs.

use std::io;
use std::time::Duration;

use lectoscan_net::{Error, Stop};
use reqwest::{Client, Method, Response, StatusCode, Url};

const CONNECT: Duration = Duration::from_secs(5);
/// For everything but a page.
const ANSWER: Duration = Duration::from_secs(10);
/// A page: the scanner may still be reading it.
pub(crate) const PAGE: Duration = Duration::from_secs(120);
/// Nothing came for this long while a page was sent.
const STALLED: Duration = Duration::from_secs(60);
/// More is no page.
const MOST: usize = 256 * 1024 * 1024;

/// A scanner's eSCL root.
#[derive(Debug, Clone)]
pub(crate) struct Root {
    client: Client,
    base: Url,
}

pub(crate) fn unreachable(e: &reqwest::Error) -> Error {
    let kind = if e.is_timeout() {
        io::ErrorKind::TimedOut
    } else if e.is_connect() {
        io::ErrorKind::NotConnected
    } else {
        io::ErrorKind::ConnectionAborted
    };
    // without the address: it stays out of the log
    Error::Unreachable(kind.into())
}

impl Root {
    /// `address` as [`crate::Found`] has it.
    pub fn new(address: &str) -> Result<Root, Error> {
        // an error only says that one is installed already; deprecated only because it lacks the
        // post-quantum key exchange
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
        let bad = |_| Error::Protocol("the scanner's address is unusable".to_owned());
        let base = Url::parse(address.trim_end_matches('/')).map_err(bad)?;
        if !matches!(base.scheme(), "http" | "https") || base.host_str().is_none() {
            return Err(Error::Protocol(
                "the scanner's address is unusable".to_owned(),
            ));
        }
        let client = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(CONNECT)
            .read_timeout(STALLED.max(PAGE))
            // a scanner makes its own certificate: it hides the pages from listeners, but does
            // not prove which scanner it is
            .danger_accept_invalid_certs(true)
            .user_agent(concat!("Lectoscan/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|e| unreachable(&e))?;
        Ok(Root { client, base })
    }

    /// `path` under the root, or from the server's top when it starts with `/`. A whole address
    /// (some scanners name jobs so) counts with its path only: nothing is ever asked elsewhere.
    fn url(&self, path: &str) -> Url {
        let mut url = self.base.clone();
        let path = match Url::parse(path) {
            Ok(u) if u.has_host() => u.path().to_owned(),
            _ if path.starts_with('/') => path.to_owned(),
            _ => format!("{}/{path}", self.base.path().trim_end_matches('/')),
        };
        url.set_path(&path);
        url
    }

    pub async fn send(
        &self,
        m: Method,
        path: &str,
        body: Option<String>,
        wait: Duration,
    ) -> Result<Response, Error> {
        let mut r = self.client.request(m, self.url(path));
        if let Some(b) = body {
            r = r.header("Content-Type", "text/xml").body(b);
        }
        match tokio::time::timeout(wait, r.send()).await {
            Ok(Ok(r)) => Ok(r),
            Ok(Err(e)) => Err(unreachable(&e)),
            Err(_) => Err(Error::Unreachable(io::ErrorKind::TimedOut.into())),
        }
    }

    /// The document at `path`.
    pub async fn text(&self, path: &str) -> Result<String, Error> {
        let r = self.send(Method::GET, path, None, ANSWER).await?;
        if r.status() != StatusCode::OK {
            return Err(Error::Rejected(format!("HTTP {}", r.status().as_u16())));
        }
        let bytes = body(r, None).await?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    pub async fn post(&self, path: &str, xml: String) -> Result<Response, Error> {
        self.send(Method::POST, path, Some(xml), ANSWER).await
    }

    pub async fn delete(&self, path: &str) {
        let _ = self.send(Method::DELETE, path, None, ANSWER).await;
    }
}

/// The answer's body, whole or an error; a page's [`Stop`] hears of every piece.
pub(crate) async fn body(mut r: Response, page: Option<&Stop>) -> Result<Vec<u8>, Error> {
    let mut all = Vec::new();
    loop {
        let piece = tokio::time::timeout(STALLED, r.chunk());
        match piece.await {
            Ok(Ok(Some(b))) if all.len() + b.len() <= MOST => {
                if let Some(s) = page {
                    s.heard();
                }
                all.extend_from_slice(&b);
            }
            Ok(Ok(Some(_))) => return Err(Error::Protocol("a page without end".to_owned())),
            Ok(Ok(None)) => return Ok(all),
            Ok(Err(e)) => return Err(unreachable(&e)),
            Err(_) => return Err(Error::Unreachable(io::ErrorKind::TimedOut.into())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jobs_are_only_asked_for_at_the_scanner_itself() {
        let r = Root::new("http://192.0.2.7:8080/eSCL/").unwrap();
        for (path, is) in [
            ("ScannerStatus", "http://192.0.2.7:8080/eSCL/ScannerStatus"),
            ("/eSCL/ScanJobs/1", "http://192.0.2.7:8080/eSCL/ScanJobs/1"),
            (
                "http://printer.local/eSCL/ScanJobs/1",
                "http://192.0.2.7:8080/eSCL/ScanJobs/1",
            ),
            ("https://198.51.100.9:443/x", "http://192.0.2.7:8080/x"),
        ] {
            assert_eq!(r.url(path).as_str(), is);
        }
        for bad in ["", "ftp://192.0.2.7/", "192.0.2.7"] {
            assert!(Root::new(bad).is_err(), "{bad}");
        }
    }
}
