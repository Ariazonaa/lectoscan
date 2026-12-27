//! A WebDAV server as a destination (Nextcloud, ownCloud, a NAS, storage at a provider): a small
//! client that puts finished files into a folder there.
//!
//! The user gives the server's WebDAV address, a user name, a password (best an app password) and
//! a folder below the address, which is made when it is missing. An existing file is never
//! replaced: a name that is taken gets `-2`, `-3` and so on, like in a folder on this PC, and
//! the upload itself says `If-None-Match: *`, so a file that appears in between is safe as well.
//!
//! The connection is the one of [`crate::paperless`]: HTTPS unless the user typed `http://`,
//! certificates checked against the system's store, no proxy, no redirects, timeouts. The user
//! name and password are sent only in the `Authorization` header and never appear in an error or
//! the log.

use std::time::Duration;

use reqwest::header::{CONTENT_TYPE, IF_NONE_MATCH};
use reqwest::{Client, Method, StatusCode, Url};

use crate::i18n::{t, tf};
use crate::paperless;

/// How many names are tried before giving up (`name`, `name-2`, …).
const MAX_NAMES: u32 = 1000;

/// Why talking to the WebDAV server failed. The texts are for the log and name no address,
/// folder or user.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("no server address")]
    NoUrl,
    #[error("the server address cannot be read")]
    BadUrl,
    #[error("the server address uses neither https nor http")]
    Scheme,
    #[error("no user name")]
    NoUser,
    #[error("no password")]
    NoPassword,
    #[error("the folder's name cannot be used")]
    BadFolder,
    #[error("user name or password refused (401)")]
    Unauthorized,
    #[error("the user may not do this (403)")]
    Forbidden,
    #[error("nothing at this address (404)")]
    NotFound,
    #[error("no WebDAV at this address")]
    NotWebdav,
    #[error("the server redirects to another address ({0})")]
    Redirect(u16),
    #[error("no space left on the server (507)")]
    Full,
    #[error("the file is too large for the server (413)")]
    TooLarge,
    #[error("server error {0}")]
    Server(u16),
    #[error("unexpected answer {0}")]
    Status(u16),
    #[error("every name is taken")]
    NamesTaken,
    #[error("no answer in time")]
    Timeout,
    #[error("the server's certificate was not accepted: {0}")]
    Certificate(String),
    #[error("no connection: {0}")]
    Connect(String),
    #[error("{0}")]
    Other(String),
}

impl Error {
    /// See [`paperless::Error::temporary`]; a full server may have room again later.
    pub fn temporary(&self) -> bool {
        match self {
            Error::Timeout
            | Error::Connect(_)
            | Error::Server(_)
            | Error::Full
            | Error::Other(_) => true,
            // also locked: somebody else is writing there
            Error::Status(code) => matches!(code, 408 | 423 | 425 | 429),
            _ => false,
        }
    }

    /// Whether the server did not answer at all.
    pub fn away(&self) -> bool {
        matches!(self, Error::Timeout | Error::Connect(_))
    }
}

/// The shared address and connection errors. The others are Paperless-ngx's own and never come
/// from the shared parts.
impl From<paperless::Error> for Error {
    fn from(e: paperless::Error) -> Error {
        use paperless::Error as P;
        match e {
            P::NoUrl => Error::NoUrl,
            P::BadUrl => Error::BadUrl,
            P::Scheme => Error::Scheme,
            P::Timeout => Error::Timeout,
            P::Certificate(d) => Error::Certificate(d),
            P::Connect(d) => Error::Connect(d),
            other => Error::Other(other.to_string()),
        }
    }
}

/// The message for `e` in the active language.
pub fn error_message(e: &Error) -> String {
    match e {
        Error::NoUrl => t("webdav.error.no_url"),
        Error::BadUrl => t("webdav.error.bad_url"),
        Error::Scheme => t("webdav.error.scheme"),
        Error::NoUser => t("webdav.error.no_user"),
        Error::NoPassword => t("webdav.error.no_password"),
        Error::BadFolder => t("webdav.error.bad_folder"),
        Error::Unauthorized => t("webdav.error.unauthorized"),
        Error::Forbidden => t("webdav.error.forbidden"),
        Error::NotFound => t("webdav.error.not_found"),
        Error::NotWebdav => t("webdav.error.not_webdav"),
        Error::Redirect(c) => tf("webdav.error.redirect", &[("code", &c.to_string())]),
        Error::Full => t("webdav.error.full"),
        Error::TooLarge => t("webdav.error.too_large"),
        Error::Server(c) => tf("webdav.error.server", &[("code", &c.to_string())]),
        Error::Status(c) => tf("webdav.error.status", &[("code", &c.to_string())]),
        Error::NamesTaken => t("webdav.error.names_taken"),
        Error::Timeout => t("webdav.error.timeout"),
        Error::Certificate(d) => tf("webdav.error.certificate", &[("error", d)]),
        Error::Connect(d) => tf("webdav.error.connect", &[("error", d)]),
        Error::Other(d) => tf("webdav.error.other", &[("error", d)]),
    }
}

/// The error an answer that is no success stands for.
fn status_error(s: StatusCode) -> Error {
    let code = s.as_u16();
    match s {
        StatusCode::UNAUTHORIZED => Error::Unauthorized,
        StatusCode::FORBIDDEN => Error::Forbidden,
        StatusCode::NOT_FOUND => Error::NotFound,
        StatusCode::PAYLOAD_TOO_LARGE => Error::TooLarge,
        StatusCode::INSUFFICIENT_STORAGE => Error::Full,
        _ if s.is_redirection() => Error::Redirect(code),
        _ if s.is_server_error() => Error::Server(code),
        _ => Error::Status(code),
    }
}

/// The WebDAV address `input`, ending in `/`. Without a scheme it is HTTPS; `http://` only when
/// typed.
pub fn base_url(input: &str) -> Result<Url, Error> {
    Ok(paperless::server_url(input)?)
}

/// Whether `input` asks for plain HTTP (the password would travel unencrypted).
pub fn is_plain_http(input: &str) -> bool {
    base_url(input).is_ok_and(|u| u.scheme() == "http")
}

/// The host of `input`, to keep it out of the log.
pub fn host(input: &str) -> Option<String> {
    base_url(input)
        .ok()
        .and_then(|u| u.host_str().map(str::to_owned))
}

/// The parts of the folder `input` below the address (`Scans/Post`), empty for the address
/// itself. `.` and `..` are refused: the files stay below the address.
pub fn folder_parts(input: &str) -> Result<Vec<String>, Error> {
    let parts: Vec<String> = input
        .split(['/', '\\'])
        .map(|p| p.trim().to_owned())
        .filter(|p| !p.is_empty())
        .collect();
    if parts
        .iter()
        .any(|p| p == "." || p == ".." || p.chars().any(char::is_control))
    {
        return Err(Error::BadFolder);
    }
    Ok(parts)
}

/// A WebDAV server reached as one user.
pub struct Server {
    base: Url,
    user: String,
    password: String,
    client: Client,
}

impl std::fmt::Debug for Server {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // never the password, the user or the address
        f.write_str("Server { .. }")
    }
}

impl Server {
    /// The server at `url` (see [`base_url`]) as `user` with `password`; each request ends after
    /// `timeout`.
    pub fn new(url: &str, user: &str, password: &str, timeout: Duration) -> Result<Server, Error> {
        let base = base_url(url)?;
        let user = user.trim();
        if user.is_empty() {
            return Err(Error::NoUser);
        }
        if password.is_empty() {
            return Err(Error::NoPassword);
        }
        Ok(Server {
            base,
            user: user.to_owned(),
            password: password.to_owned(),
            client: paperless::client(timeout)?,
        })
    }

    /// The address of `parts` below the base; a folder's ends in `/`.
    fn at(&self, parts: &[&str], folder: bool) -> Url {
        let mut url = self.base.clone();
        // an http(s) address always has a path to add to
        if let Ok(mut path) = url.path_segments_mut() {
            path.pop_if_empty().extend(parts);
            if folder {
                path.push("");
            }
        }
        url
    }

    async fn send(&self, req: reqwest::RequestBuilder) -> Result<StatusCode, Error> {
        let resp = req
            .basic_auth(&self.user, Some(&self.password))
            .send()
            .await
            .map_err(paperless::request_error)?;
        Ok(resp.status())
    }

    /// Whether something is at `url`: `PROPFIND` with depth 0, answered with 207.
    async fn exists(&self, url: Url) -> Result<bool, Error> {
        const ASK: &str = r#"<?xml version="1.0" encoding="utf-8"?><propfind xmlns="DAV:"><prop><resourcetype/></prop></propfind>"#;
        let method = Method::from_bytes(b"PROPFIND").map_err(|e| Error::Other(e.to_string()))?;
        let req = self
            .client
            .request(method, url)
            .header("Depth", "0")
            .header(CONTENT_TYPE, "application/xml; charset=utf-8")
            .body(ASK);
        match self.send(req).await? {
            StatusCode::MULTI_STATUS => Ok(true),
            StatusCode::NOT_FOUND => Ok(false),
            // a web page answers 200, a server without WebDAV refuses the method
            StatusCode::OK | StatusCode::METHOD_NOT_ALLOWED | StatusCode::NOT_IMPLEMENTED => {
                Err(Error::NotWebdav)
            }
            other => Err(status_error(other)),
        }
    }

    /// Checks the address, the user and the password. Whether the folder is there already is
    /// the answer; it is made with the first upload.
    pub async fn check(&self, folder: &[String]) -> Result<bool, Error> {
        if !self.exists(self.at(&[], true)).await? {
            return Err(Error::NotFound);
        }
        let parts: Vec<&str> = folder.iter().map(String::as_str).collect();
        if parts.is_empty() {
            return Ok(true);
        }
        self.exists(self.at(&parts, true)).await
    }

    /// Makes `folder` with every missing folder above it.
    async fn make_folder(&self, folder: &[&str]) -> Result<(), Error> {
        if folder.is_empty() || self.exists(self.at(folder, true)).await? {
            return Ok(());
        }
        let method = Method::from_bytes(b"MKCOL").map_err(|e| Error::Other(e.to_string()))?;
        for n in 1..=folder.len() {
            let url = self.at(&folder[..n], true);
            let status = self.send(self.client.request(method.clone(), url)).await?;
            // 405: it is there already
            if !status.is_success() && status != StatusCode::METHOD_NOT_ALLOWED {
                return Err(status_error(status));
            }
        }
        Ok(())
    }

    /// Puts `data` as `<stem>.<ext>` into `folder` (made when missing), under the next free name
    /// when that one is taken. Returns the file's place below the address (`Scans/Brief.pdf`).
    pub async fn upload(
        &self,
        folder: &[String],
        stem: &str,
        ext: &str,
        data: &[u8],
    ) -> Result<String, Error> {
        self.put(folder, stem, ext, data, None).await
    }

    /// Like [`upload`](Self::upload) for a file that was tried before: one of its names with
    /// exactly this content is taken for it, for an earlier try may have arrived although its
    /// answer did not. Not one of `others`, which are other files of the same document.
    pub async fn upload_again(
        &self,
        folder: &[String],
        stem: &str,
        ext: &str,
        data: &[u8],
        others: &[String],
    ) -> Result<String, Error> {
        self.put(folder, stem, ext, data, Some(others)).await
    }

    /// Whether the file at `url` is exactly `data`; `false` when it may not be read.
    async fn same(&self, url: Url, data: &[u8]) -> Result<bool, Error> {
        let resp = self
            .client
            .get(url)
            .basic_auth(&self.user, Some(&self.password))
            .send()
            .await
            .map_err(paperless::request_error)?;
        if !resp.status().is_success() {
            return Ok(false);
        }
        Ok(paperless::same_content(resp, data).await?)
    }

    async fn put(
        &self,
        folder: &[String],
        stem: &str,
        ext: &str,
        data: &[u8],
        again: Option<&[String]>,
    ) -> Result<String, Error> {
        let dir: Vec<&str> = folder.iter().map(String::as_str).collect();
        self.make_folder(&dir).await?;
        let kind = if ext == "pdf" {
            "application/pdf"
        } else {
            "image/jpeg"
        };
        for n in 1..=MAX_NAMES {
            let name = if n == 1 {
                format!("{stem}.{ext}")
            } else {
                format!("{stem}-{n}.{ext}")
            };
            let parts = [dir.as_slice(), &[name.as_str()]].concat();
            let url = self.at(&parts, false);
            // asked first: not every server heeds If-None-Match
            if self.exists(url.clone()).await? {
                let place = parts.join("/");
                if again.is_some_and(|others| !others.contains(&place))
                    && self.same(url, data).await?
                {
                    return Ok(place);
                }
                continue;
            }
            let req = self
                .client
                .put(url)
                .header(CONTENT_TYPE, kind)
                .header(IF_NONE_MATCH, "*")
                .body(data.to_vec());
            match self.send(req).await? {
                s if s.is_success() => return Ok(parts.join("/")),
                StatusCode::PRECONDITION_FAILED => {}
                other => return Err(status_error(other)),
            }
        }
        Err(Error::NamesTaken)
    }
}
