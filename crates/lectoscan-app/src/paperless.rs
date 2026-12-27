//! Paperless-ngx as a destination: a small client for its REST API.
//!
//! Lectoscan sends a finished PDF with `POST /api/documents/post_document/` (multipart, token
//! auth), with the date read from the document as `created`; Paperless-ngx answers with the id
//! of the task that consumes it. Correspondent, document type and tags are given by name and
//! looked up first; a name Paperless-ngx does not know is left out (and reported), never
//! created; so is a name the token's user may not look up (a user who may only add documents),
//! and the document is sent without it. `GET /api/ui_settings/` checks the address and the token
//! and answers with the token's user; a user without the right to view the UI settings gets 403
//! there, then `GET /api/profile/` (any valid token) does (`GET /api/` only redirects to the
//! schema view in Paperless-ngx 3).
//!
//! The connection: HTTPS unless the user typed `http://`; certificates are checked against the
//! system's certificate store and an error is an error (no "accept anyway"); no proxy (neither
//! the system's nor one from the environment); no redirects (a token must not follow one to
//! another place); timeouts for connecting and for the whole request.
//!
//! The token is sent only in the `Authorization` header and never appears in an error or the
//! log. Errors are plain English for the log ([`Error`]'s `Display`); [`error_message`] gives the
//! user's language.

use std::fmt::Write as _;
use std::time::Duration;

use reqwest::header::{ACCEPT, AUTHORIZATION, CONTENT_TYPE, HeaderValue};
use reqwest::{Client, Response, StatusCode, Url};
use serde_json::Value;

use crate::i18n::{t, tf};

/// Longest wait for a connection.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// Longest wait for the answer to the connection check and the lookups.
pub const CHECK_TIMEOUT: Duration = Duration::from_secs(20);
/// Longest time for an upload (a large PDF over a slow line).
pub const UPLOAD_TIMEOUT: Duration = Duration::from_secs(300);

/// Why talking to Paperless-ngx failed. The texts are for the log and name no address or token.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("no server address")]
    NoUrl,
    #[error("the server address cannot be read")]
    BadUrl,
    #[error("the server address uses neither https nor http")]
    Scheme,
    #[error("no API token")]
    NoToken,
    #[error("the token was refused (401)")]
    Unauthorized,
    #[error("the token's user may not do this (403)")]
    Forbidden,
    #[error("no Paperless-ngx API at this address (404)")]
    NotFound,
    #[error("the server redirects to another address ({0})")]
    Redirect(u16),
    #[error("server error {0}")]
    Server(u16),
    #[error("unexpected answer {0}")]
    Status(u16),
    #[error("the answer does not come from Paperless-ngx")]
    NotPaperless,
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
    /// Whether the same request may work later without anybody changing anything: no connection,
    /// no answer, a fault of the server. A token that is refused stays refused.
    pub fn temporary(&self) -> bool {
        match self {
            Error::Timeout | Error::Connect(_) | Error::Server(_) | Error::Other(_) => true,
            // too slow, too early, too many requests
            Error::Status(code) => matches!(code, 408 | 425 | 429),
            _ => false,
        }
    }

    /// Whether the server did not answer at all.
    pub fn away(&self) -> bool {
        matches!(self, Error::Timeout | Error::Connect(_))
    }
}

/// The message for `e` in the active language.
pub fn error_message(e: &Error) -> String {
    match e {
        Error::NoUrl => t("paperless.error.no_url"),
        Error::BadUrl => t("paperless.error.bad_url"),
        Error::Scheme => t("paperless.error.scheme"),
        Error::NoToken => t("paperless.error.no_token"),
        Error::Unauthorized => t("paperless.error.unauthorized"),
        Error::Forbidden => t("paperless.error.forbidden"),
        Error::NotFound => t("paperless.error.not_found"),
        Error::Redirect(code) => tf("paperless.error.redirect", &[("code", &code.to_string())]),
        Error::Server(code) => tf("paperless.error.server", &[("code", &code.to_string())]),
        Error::Status(code) => tf("paperless.error.status", &[("code", &code.to_string())]),
        Error::NotPaperless => t("paperless.error.not_paperless"),
        Error::Timeout => t("paperless.error.timeout"),
        Error::Certificate(detail) => tf("paperless.error.certificate", &[("error", detail)]),
        Error::Connect(detail) => tf("paperless.error.connect", &[("error", detail)]),
        Error::Other(detail) => tf("paperless.error.other", &[("error", detail)]),
    }
}

/// The base address of the Paperless-ngx at `input`, ending in `/` (the API lies below it at
/// `api/`). Without a scheme it is HTTPS; `http://` only when typed. A trailing `/api` is left
/// off, so the address of the API works as well as the one of the web page.
pub fn base_url(input: &str) -> Result<Url, Error> {
    let mut url = server_url(input)?;
    let path = url.path().trim_end_matches('/');
    let path = path.strip_suffix("/api").unwrap_or(path);
    let path = format!("{path}/");
    url.set_path(&path);
    Ok(url)
}

/// The address `input` of a server documents are sent to, ending in `/`: HTTPS without a scheme,
/// no credentials, query or fragment.
pub(crate) fn server_url(input: &str) -> Result<Url, Error> {
    let input = input.trim();
    if input.is_empty() {
        return Err(Error::NoUrl);
    }
    let with_scheme = if input.contains("://") {
        input.to_owned()
    } else {
        format!("https://{input}")
    };
    let mut url = Url::parse(&with_scheme).map_err(|_| Error::BadUrl)?;
    if !matches!(url.scheme(), "https" | "http") {
        return Err(Error::Scheme);
    }
    // no credentials in the address (the token is the credential), and it names a server
    if url.host_str().is_none_or(str::is_empty) || !url.username().is_empty() {
        return Err(Error::BadUrl);
    }
    if url.password().is_some() {
        return Err(Error::BadUrl);
    }
    url.set_query(None);
    url.set_fragment(None);
    let path = format!("{}/", url.path().trim_end_matches('/'));
    url.set_path(&path);
    Ok(url)
}

/// Whether `input` asks for plain HTTP (the token would travel unencrypted).
pub fn is_plain_http(input: &str) -> bool {
    base_url(input).is_ok_and(|u| u.scheme() == "http")
}

/// The host of `input`, to keep it out of the log.
pub fn host(input: &str) -> Option<String> {
    base_url(input)
        .ok()
        .and_then(|u| u.host_str().map(str::to_owned))
}

/// What the connection check found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerInfo {
    /// Paperless-ngx's version, when it says it (header `X-Version`).
    pub version: Option<String>,
}

/// A document to upload.
#[derive(Debug, Clone)]
pub struct Upload<'a> {
    /// The file name Paperless-ngx sees (with `.pdf`).
    pub file_name: &'a str,
    /// The document's title.
    pub title: &'a str,
    pub pdf: &'a [u8],
    /// Names to look up; empty ones are not used.
    pub correspondent: &'a str,
    pub document_type: &'a str,
    pub tags: &'a [String],
    /// The date the document bears (year, month, day), sent as `created`; `None` (or no real
    /// date): Paperless-ngx finds one itself.
    pub created: Option<(i32, u8, u8)>,
}

/// An accepted upload.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Sent {
    /// The id of the task that consumes the document.
    pub task: String,
    /// Correspondent, document type or tag names Paperless-ngx does not know (left out).
    pub missing: Vec<String>,
    /// Names the token's user may not look up (403; left out).
    pub not_allowed: Vec<String>,
}

/// A Paperless-ngx server reached with one token.
pub struct Server {
    base: Url,
    token: String,
    client: Client,
}

impl std::fmt::Debug for Server {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // never the token, never the address
        f.write_str("Server { .. }")
    }
}

/// rustls' crypto for every client in the process: ring, as the updater uses it (aws-lc-rs would
/// need a C and assembler tool chain for the build). rustls marks it deprecated only because it
/// lacks the post-quantum key exchange.
#[allow(deprecated)]
pub(crate) fn crypto() {
    // an error only says that one is installed already
    let _ = rustls::crypto::ring::default_provider().install_default();
}

/// The HTTP client for sending documents (see the module's notes on the connection); requests
/// end after `timeout`.
pub(crate) fn client(timeout: Duration) -> Result<Client, Error> {
    crypto();
    Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        // shorter than the whole request, so a missing server reads as such
        .connect_timeout(CONNECT_TIMEOUT.min(timeout / 2))
        .timeout(timeout)
        .user_agent(concat!("Lectoscan/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| Error::Other(cause(&e)))
}

impl Server {
    /// The server at `url` (see [`base_url`]) with `token`; requests end after `timeout`.
    pub fn new(url: &str, token: &str, timeout: Duration) -> Result<Server, Error> {
        let base = base_url(url)?;
        let token = token.trim();
        if token.is_empty() {
            return Err(Error::NoToken);
        }
        let client = client(timeout)?;
        Ok(Server {
            base,
            token: token.to_owned(),
            client,
        })
    }

    fn api(&self, path: &str) -> Url {
        // the base ends in '/', the path is ours: joining cannot fail
        self.base.join(path).unwrap_or_else(|_| self.base.clone())
    }

    fn auth(&self) -> Result<HeaderValue, Error> {
        let mut v = HeaderValue::from_str(&format!("Token {}", self.token))
            .map_err(|_| Error::Unauthorized)?;
        v.set_sensitive(true);
        Ok(v)
    }

    async fn send(&self, req: reqwest::RequestBuilder) -> Result<Response, Error> {
        let resp = req
            .header(AUTHORIZATION, self.auth()?)
            .header(ACCEPT, "application/json")
            .send()
            .await
            .map_err(request_error)?;
        match status_error(resp.status()) {
            Some(e) => Err(e),
            None => Ok(resp),
        }
    }

    async fn json(resp: Response) -> Result<Value, Error> {
        let bytes = resp.bytes().await.map_err(request_error)?;
        serde_json::from_slice(&bytes).map_err(|_| Error::NotPaperless)
    }

    /// Checks the address and the token: `GET /api/ui_settings/` must answer with the token's
    /// user and Paperless-ngx's settings. A user without the right to view them (403 in
    /// Paperless-ngx 3) may still add documents: then `GET /api/profile/`, which every valid
    /// token may read, must answer with the user's profile.
    pub async fn check(&self) -> Result<ServerInfo, Error> {
        let (resp, profile) = match self
            .send(self.client.get(self.api("api/ui_settings/")))
            .await
        {
            Err(Error::Forbidden) => (
                self.send(self.client.get(self.api("api/profile/"))).await?,
                true,
            ),
            other => (other?, false),
        };
        let version = resp
            .headers()
            .get("x-version")
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        let body = Self::json(resp).await?;
        let known = if profile {
            body.get("email").is_some()
        } else {
            body.get("user").is_some() && body.get("settings").is_some()
        };
        if !known {
            return Err(Error::NotPaperless);
        }
        Ok(ServerInfo { version })
    }

    /// The id of the object called `name` (case does not matter) at `endpoint`
    /// (`correspondents`, `document_types`, `tags`); `None` when there is none.
    pub async fn lookup(&self, endpoint: &str, name: &str) -> Result<Option<u64>, Error> {
        let mut url = self.api(&format!("api/{endpoint}/"));
        url.query_pairs_mut()
            .append_pair("name__iexact", name)
            .append_pair("page_size", "1");
        let body = Self::json(self.send(self.client.get(url)).await?).await?;
        let results = body
            .get("results")
            .and_then(Value::as_array)
            .ok_or(Error::NotPaperless)?;
        Ok(results
            .iter()
            .find(|r| {
                r.get("name")
                    .and_then(Value::as_str)
                    .is_none_or(|n| n.to_lowercase() == name.to_lowercase())
            })
            .and_then(|r| r.get("id"))
            .and_then(Value::as_u64))
    }

    /// Whether Paperless-ngx has exactly `pdf` already under `title`: an earlier upload may have
    /// arrived although its answer did not. What cannot be found out counts as no; then
    /// Paperless-ngx's own check for duplicates is left.
    pub async fn has(&self, title: &str, pdf: &[u8]) -> Result<bool, Error> {
        let known = |r: Result<bool, Error>| match r {
            Err(e) if !e.temporary() => Ok(false),
            other => other,
        };
        known(self.look_for(title, pdf).await)
    }

    async fn look_for(&self, title: &str, pdf: &[u8]) -> Result<bool, Error> {
        let mut url = self.api("api/documents/");
        url.query_pairs_mut()
            .append_pair("title__iexact", title)
            .append_pair("ordering", "-added")
            .append_pair("page_size", "10");
        let body = Self::json(self.send(self.client.get(url)).await?).await?;
        let results = body.get("results").and_then(Value::as_array);
        for r in results.ok_or(Error::NotPaperless)? {
            let named = r.get("title").and_then(Value::as_str);
            let (Some(id), true) = (
                r.get("id").and_then(Value::as_u64),
                named.is_some_and(|n| n.to_lowercase() == title.to_lowercase()),
            ) else {
                continue;
            };
            let url = self.api(&format!("api/documents/{id}/download/?original=true"));
            if same_content(self.send(self.client.get(url)).await?, pdf).await? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Uploads `doc`; returns the task id and the names that were left out.
    pub async fn upload(&self, doc: &Upload<'_>) -> Result<Sent, Error> {
        let mut fields: Vec<(&str, String)> = vec![("title", doc.title.to_owned())];
        if let Some(day) = doc.created.and_then(created) {
            fields.push(("created", day));
        }
        let mut missing = Vec::new();
        let mut not_allowed = Vec::new();
        let wanted = [
            ("correspondent", "correspondents", doc.correspondent),
            ("document_type", "document_types", doc.document_type),
        ];
        let tags = doc.tags.iter().map(|t| ("tags", "tags", t.as_str()));
        for (field, endpoint, name) in wanted.into_iter().chain(tags) {
            let name = name.trim();
            if name.is_empty() {
                continue;
            }
            match self.lookup(endpoint, name).await {
                Ok(Some(id)) => fields.push((field, id.to_string())),
                Ok(None) => missing.push(name.to_owned()),
                // a user who may add documents but not view tags (or the others): the document
                // goes without the name, as with a name Paperless-ngx does not know
                Err(Error::Forbidden) => not_allowed.push(name.to_owned()),
                Err(e) => return Err(e),
            }
        }
        let boundary = boundary();
        let body = multipart(&boundary, &fields, doc.file_name, doc.pdf);
        let req = self
            .client
            .post(self.api("api/documents/post_document/"))
            .header(
                CONTENT_TYPE,
                format!("multipart/form-data; boundary={boundary}"),
            )
            .body(body);
        let body = Self::json(self.send(req).await?).await?;
        // the answer is the task id as a JSON string
        let task = match body {
            Value::String(s) => s,
            Value::Object(o) => o
                .get("task_id")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .ok_or(Error::NotPaperless)?,
            _ => return Err(Error::NotPaperless),
        };
        Ok(Sent {
            task,
            missing,
            not_allowed,
        })
    }
}

/// Whether the answer's body is exactly `data`; one of another length is not read.
pub(crate) async fn same_content(mut resp: Response, data: &[u8]) -> Result<bool, Error> {
    if resp
        .content_length()
        .is_some_and(|n| n != data.len() as u64)
    {
        return Ok(false);
    }
    let mut at = 0;
    while let Some(part) = resp.chunk().await.map_err(request_error)? {
        if data.get(at..at + part.len()) != Some(&part[..]) {
            return Ok(false);
        }
        at += part.len();
    }
    Ok(at == data.len())
}

/// The error a status stands for; `None` for success.
fn status_error(s: StatusCode) -> Option<Error> {
    let code = s.as_u16();
    match s {
        _ if s.is_success() => None,
        StatusCode::UNAUTHORIZED => Some(Error::Unauthorized),
        StatusCode::FORBIDDEN => Some(Error::Forbidden),
        StatusCode::NOT_FOUND => Some(Error::NotFound),
        _ if s.is_redirection() => Some(Error::Redirect(code)),
        _ if s.is_server_error() => Some(Error::Server(code)),
        _ => Some(Error::Status(code)),
    }
}

/// The innermost cause of `e`, without the address (reqwest names it in its own text).
fn cause(e: &(dyn std::error::Error + 'static)) -> String {
    let mut last = e.to_string();
    let mut next = e.source();
    while let Some(s) = next {
        last = s.to_string();
        next = s.source();
    }
    last
}

/// Whether a certificate check failed somewhere in `e`'s causes. rustls' error sits inside an
/// I/O error, often inside another one, and `source()` skips the inner error of an I/O error:
/// look into those as well.
fn certificate_error(e: &(dyn std::error::Error + 'static)) -> Option<String> {
    if let Some(tls @ rustls::Error::InvalidCertificate(_)) = e.downcast_ref::<rustls::Error>() {
        return Some(tls.to_string());
    }
    if let Some(inner) = e
        .downcast_ref::<std::io::Error>()
        .and_then(std::io::Error::get_ref)
        && let Some(found) = certificate_error(inner)
    {
        return Some(found);
    }
    e.source().and_then(certificate_error)
}

pub(crate) fn request_error(e: reqwest::Error) -> Error {
    let e = e.without_url();
    if let Some(c) = certificate_error(&e) {
        return Error::Certificate(c);
    }
    // a connection that cannot be made in time is no server there, not a slow one
    if e.is_connect() {
        return Error::Connect(cause(&e));
    }
    if e.is_timeout() {
        return Error::Timeout;
    }
    Error::Other(cause(&e))
}

/// `created` as Paperless-ngx takes it, the day only (`2026-11-03`); `None` for no real date.
fn created((y, m, d): (i32, u8, u8)) -> Option<String> {
    let month = time::Month::try_from(m).ok()?;
    ((1..=9999).contains(&y) && time::Date::from_calendar_date(y, month, d).is_ok())
        .then(|| format!("{y:04}-{m:02}-{d:02}"))
}

/// A multipart boundary that does not occur in the parts (practically: 32 random-looking hex
/// digits from the time, the process and a counter).
fn boundary() -> String {
    use std::hash::{BuildHasher, Hasher};
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let mut out = String::from("lectoscan-");
    for i in 0..2u64 {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u64(N.fetch_add(1, Ordering::Relaxed));
        h.write_u64(i);
        h.write_u128(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos()),
        );
        let _ = write!(out, "{:016x}", h.finish());
    }
    out
}

/// `text` safe inside a quoted header parameter: no quotes, no line breaks.
fn quoted(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '"' | '\r' | '\n' | '\\' => '_',
            c => c,
        })
        .collect()
}

/// A `multipart/form-data` body: the text `fields` (a name may repeat, as `tags` does), then the
/// PDF as the field `document`.
pub fn multipart(
    boundary: &str,
    fields: &[(&str, String)],
    file_name: &str,
    pdf: &[u8],
) -> Vec<u8> {
    let mut out = Vec::with_capacity(pdf.len() + 512);
    for (name, value) in fields {
        out.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n"
            )
            .as_bytes(),
        );
    }
    out.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"document\"; filename=\"{}\"\r\nContent-Type: application/pdf\r\n\r\n",
            quoted(file_name)
        )
        .as_bytes(),
    );
    out.extend_from_slice(pdf);
    out.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_default_to_https_and_end_below_the_api() {
        let b = |s: &str| base_url(s).map(|u| u.to_string());
        assert_eq!(
            b("paperless.example"),
            Ok("https://paperless.example/".into())
        );
        assert_eq!(
            b(" https://paperless.example:8443/archiv/api/ "),
            Ok("https://paperless.example:8443/archiv/".into())
        );
        assert_eq!(
            b("http://192.0.2.10:8000"),
            Ok("http://192.0.2.10:8000/".into()),
            "http only when typed"
        );
        assert_eq!(
            b("https://paperless.example/?x=1#top"),
            Ok("https://paperless.example/".into())
        );
        assert_eq!(b(""), Err(Error::NoUrl));
        assert_eq!(b("ftp://paperless.example"), Err(Error::Scheme));
        assert_eq!(b("https://user:pw@paperless.example"), Err(Error::BadUrl));
        assert_eq!(b("https://"), Err(Error::BadUrl));
        assert!(is_plain_http("http://paperless.example"));
        assert!(!is_plain_http("paperless.example"));
        assert_eq!(
            host("https://paperless.example:8000/x"),
            Some("paperless.example".into())
        );
    }

    #[test]
    fn a_server_needs_a_token_and_never_shows_it() {
        assert_eq!(
            Server::new("https://paperless.example", " ", CHECK_TIMEOUT).unwrap_err(),
            Error::NoToken
        );
        let s = Server::new(
            "https://paperless.example",
            "0123456789abcdef",
            CHECK_TIMEOUT,
        )
        .unwrap();
        assert_eq!(format!("{s:?}"), "Server { .. }");
    }

    #[test]
    fn statuses_become_errors() {
        assert_eq!(status_error(StatusCode::OK), None);
        assert_eq!(
            status_error(StatusCode::UNAUTHORIZED),
            Some(Error::Unauthorized)
        );
        assert_eq!(status_error(StatusCode::FORBIDDEN), Some(Error::Forbidden));
        assert_eq!(status_error(StatusCode::NOT_FOUND), Some(Error::NotFound));
        assert_eq!(status_error(StatusCode::FOUND), Some(Error::Redirect(302)));
        assert_eq!(
            status_error(StatusCode::BAD_GATEWAY),
            Some(Error::Server(502))
        );
        assert_eq!(
            status_error(StatusCode::BAD_REQUEST),
            Some(Error::Status(400))
        );
    }

    #[test]
    fn the_created_date_is_the_day_only_and_only_a_real_one() {
        assert_eq!(created((2026, 11, 3)).as_deref(), Some("2026-11-03"));
        assert_eq!(created((2028, 2, 29)).as_deref(), Some("2028-02-29"));
        for no in [
            (2026, 2, 29),
            (2026, 13, 1),
            (2026, 4, 31),
            (2026, 1, 0),
            (0, 1, 1),
        ] {
            assert_eq!(created(no), None, "{no:?}");
        }
    }

    #[test]
    fn the_multipart_body_carries_fields_and_the_pdf() {
        let fields = vec![
            ("title", "Rechnung März".to_owned()),
            ("tags", "3".to_owned()),
            ("tags", "7".to_owned()),
        ];
        let body = multipart("B", &fields, "Rech\"nung.pdf", b"%PDF-1.7 x");
        let text = String::from_utf8(body).unwrap();
        assert_eq!(
            text,
            "--B\r\nContent-Disposition: form-data; name=\"title\"\r\n\r\nRechnung März\r\n\
             --B\r\nContent-Disposition: form-data; name=\"tags\"\r\n\r\n3\r\n\
             --B\r\nContent-Disposition: form-data; name=\"tags\"\r\n\r\n7\r\n\
             --B\r\nContent-Disposition: form-data; name=\"document\"; filename=\"Rech_nung.pdf\"\r\n\
             Content-Type: application/pdf\r\n\r\n%PDF-1.7 x\r\n--B--\r\n"
        );
        let (a, b) = (boundary(), boundary());
        assert_ne!(a, b);
        assert_eq!(a.len(), "lectoscan-".len() + 32);
    }
}
