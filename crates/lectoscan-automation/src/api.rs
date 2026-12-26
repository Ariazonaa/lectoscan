//! The local HTTP API for scripts, version 1. Every request needs the token
//! (`Authorization: Bearer <token>`); requests a web page makes (they carry an `Origin` header)
//! are refused, so a web site in the browser cannot reach it even on 127.0.0.1.
//!
//! - `GET /api/v1/status`: connected, scanning, paper in the feeder, the document saved last
//! - `GET /api/v1/profiles`: the profiles
//! - `POST /api/v1/scan` with `{"profile": "<name or id>"}` (empty or none: the active one):
//!   scans and saves as the panel's Scan button does; answers when the documents are saved
//! - `GET /api/v1/recent`: the recently saved documents
//! - `GET /api/v1/events`: server-sent events (`scan_started`, `page`, `saved`, `scan_failed`,
//!   `scan_finished`)

use std::convert::Infallible;
use std::net::{IpAddr, SocketAddr};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use http_body_util::combinators::BoxBody;
use http_body_util::{BodyExt, Full, Limited};
use hyper::body::{Bytes, Frame, Incoming};
use hyper::header::{
    AUTHORIZATION, CACHE_CONTROL, CONTENT_TYPE, HeaderValue, ORIGIN, RETRY_AFTER, WWW_AUTHENTICATE,
};
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::{TokioIo, TokioTimer};
use serde::Deserialize;
use tokio::net::TcpListener;
use tokio::sync::{broadcast, mpsc, watch};
use tokio::task::{JoinHandle, JoinSet};

use lectoscan_doc::pdf_ocr::PdfOcrError;

use crate::hub::{Event, Hub, Job, Refused, Source};

/// Largest request body read (a scan request is a few bytes).
const MAX_BODY: usize = 4 * 1024;
/// Largest PDF read for its text, and how long a client may take to send it.
const MAX_PDF: usize = 200 << 20;
const PDF_WAIT: Duration = Duration::from_secs(300);
/// PDFs taken at a time: one is read, the others wait.
const MAX_PDFS: usize = 4;
/// Longest wait for a client's request header or body.
const CLIENT_WAIT: Duration = Duration::from_secs(10);
/// Connections served at once (event streams included); more wait until one ends.
const MAX_CONNECTIONS: usize = 16;
/// A comment line keeps an idle event stream open through proxies and tells a dead one.
const PING: Duration = Duration::from_secs(20);
/// Refused requests are logged at most this often.
const LOG_REFUSED: Duration = Duration::from_secs(60);

/// How the API runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    /// The address to listen on: 127.0.0.1 (this computer only) unless set otherwise.
    pub bind: IpAddr,
    /// The port; 0 takes a free one.
    pub port: u16,
    /// The bearer token every request must carry.
    pub token: String,
}

/// A running API.
pub struct Running {
    /// The address and port it listens on.
    pub addr: SocketAddr,
    token: Arc<Mutex<String>>,
    stop: watch::Sender<bool>,
    task: JoinHandle<()>,
}

impl Running {
    /// Replaces the token: requests with the old one are refused from now on.
    pub fn set_token(&self, token: &str) {
        *lock(&self.token) = token.to_owned();
    }

    /// Stops serving; open event streams end. A scan a request started still finishes and is
    /// saved.
    pub async fn stop(self) {
        let _ = self.stop.send(true);
        let _ = self.task.await;
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// Starts the API for `hub`. The token must be usable (see [`crate::token_ok`]).
pub async fn start(hub: Arc<Hub>, cfg: &Config) -> Result<Running, String> {
    if !crate::token_ok(&cfg.token) {
        return Err("the API token must be at least 16 visible characters".to_owned());
    }
    let listener = TcpListener::bind((cfg.bind, cfg.port)).await.map_err(|e| {
        format!(
            "the API cannot listen on {}: {e}",
            SocketAddr::new(cfg.bind, cfg.port)
        )
    })?;
    let addr = listener.local_addr().map_err(|e| e.to_string())?;
    let token = Arc::new(Mutex::new(cfg.token.clone()));
    hub.core()
        .log()
        .protect(lectoscan_app::diag::Secret::Id, &cfg.token);
    let site = Arc::new(Site {
        hub,
        token: token.clone(),
        reading: Arc::default(),
        waiting: tokio::sync::Semaphore::new(MAX_PDFS),
        refused: Mutex::new(None),
    });
    let (stop, rx) = watch::channel(false);
    let task = tokio::spawn(serve(listener, site, rx));
    Ok(Running {
        addr,
        token,
        stop,
        task,
    })
}

type Body = BoxBody<Bytes, Infallible>;

fn full(b: impl Into<Bytes>) -> Body {
    Full::new(b.into()).boxed()
}

fn reply(status: StatusCode, body: Body, kind: &'static str) -> Response<Body> {
    let mut r = Response::new(body);
    *r.status_mut() = status;
    r.headers_mut()
        .insert(CONTENT_TYPE, HeaderValue::from_static(kind));
    r.headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    r
}

fn json(status: StatusCode, v: &impl serde::Serialize) -> Response<Body> {
    let text = serde_json::to_vec(v).unwrap_or_else(|_| b"{}".to_vec());
    reply(status, full(text), "application/json")
}

fn error(status: StatusCode, message: &str) -> Response<Body> {
    json(status, &serde_json::json!({ "error": message }))
}

/// The token in an `Authorization: Bearer <token>` header's value.
pub fn bearer(v: &[u8]) -> Option<&[u8]> {
    let scheme = v.get(..7)?;
    scheme
        .eq_ignore_ascii_case(b"bearer ")
        .then(|| v[7..].trim_ascii())
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct ScanRequest {
    #[serde(default)]
    profile: String,
}

/// The profile a `POST /api/v1/scan` body asks for (name or id; empty: the active one), or why
/// the body is refused.
pub fn scan_request(body: &[u8]) -> Result<String, String> {
    if body.trim_ascii().is_empty() {
        return Ok(String::new());
    }
    serde_json::from_slice::<ScanRequest>(body)
        .map(|r| r.profile)
        .map_err(|e| e.to_string())
}

/// An event stream: the lines a pump task hands over.
struct Stream(mpsc::Receiver<Bytes>);

impl hyper::body::Body for Stream {
    type Data = Bytes;
    type Error = Infallible;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, Infallible>>> {
        self.0.poll_recv(cx).map(|b| b.map(|b| Ok(Frame::data(b))))
    }
}

/// One event in the event stream's format.
pub fn sse(e: &Event) -> String {
    let data = serde_json::to_string(e).unwrap_or_default();
    format!("event: {}\ndata: {data}\n\n", e.name())
}

/// Hands the hub's events to an event stream until the client goes.
async fn pump(mut events: broadcast::Receiver<Event>, tx: mpsc::Sender<Bytes>) {
    if tx
        .send(Bytes::from_static(b": lectoscan events\n\n"))
        .await
        .is_err()
    {
        return;
    }
    let mut ping = tokio::time::interval(PING);
    ping.tick().await;
    loop {
        let line = tokio::select! {
            () = tx.closed() => return,
            _ = ping.tick() => ": ping\n\n".to_owned(),
            e = events.recv() => match e {
                Ok(e) => sse(&e),
                Err(broadcast::error::RecvError::Lagged(n)) => format!(": {n} events missed\n\n"),
                Err(broadcast::error::RecvError::Closed) => return,
            },
        };
        if tx.send(Bytes::from(line)).await.is_err() {
            return;
        }
    }
}

/// The body of a request, at most `most` bytes within `wait`; else the answer to give.
async fn body(
    req: Request<Incoming>,
    most: usize,
    wait: Duration,
) -> Result<Bytes, Response<Body>> {
    let read = Limited::new(req.into_body(), most).collect();
    match tokio::time::timeout(wait, read).await {
        Ok(Ok(b)) => Ok(b.to_bytes()),
        Ok(Err(_)) => Err(error(StatusCode::PAYLOAD_TOO_LARGE, "request too large")),
        Err(_) => Err(error(StatusCode::REQUEST_TIMEOUT, "request too slow")),
    }
}

/// The languages in `?language=deu,eng`; `None` without. Anything else in the query is an error.
fn ocr_languages(query: &str) -> Result<Option<Vec<String>>, String> {
    if query.is_empty() {
        return Ok(None);
    }
    let list = query
        .strip_prefix("language=")
        .ok_or("only ?language=... is known")?;
    let list: Vec<String> = list.split(',').map(str::to_owned).collect();
    if list
        .iter()
        .all(|l| lectoscan_doc::ocr::valid_language_tag(l))
    {
        Ok(Some(list))
    } else {
        Err("no such language".into())
    }
}

/// Stops the reading of a PDF when it is dropped.
struct Stop(Arc<AtomicBool>);

impl Drop for Stop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

struct Site {
    hub: Arc<Hub>,
    token: Arc<Mutex<String>>,
    /// Held while a PDF is read: one at a time, more wait.
    reading: Arc<tokio::sync::Mutex<()>>,
    /// Places for the PDF being read and those that wait.
    waiting: tokio::sync::Semaphore,
    /// When a refused request was logged last.
    refused: Mutex<Option<Instant>>,
}

impl Site {
    fn log_refused(&self, why: &str) {
        let mut last = lock(&self.refused);
        if last.is_some_and(|t| t.elapsed() < LOG_REFUSED) {
            return;
        }
        *last = Some(Instant::now());
        drop(last);
        // the address and what was sent stay out of the log
        self.hub.core().log().warn(format!("API: refused {why}"));
    }

    fn authorized(&self, req: &Request<Incoming>) -> bool {
        let expected = lock(&self.token).clone();
        req.headers()
            .get(AUTHORIZATION)
            .and_then(|v| bearer(v.as_bytes()))
            .is_some_and(|given| crate::same_token(given, expected.as_bytes()))
    }

    /// Answers one request.
    async fn handle(&self, req: Request<Incoming>) -> Response<Body> {
        // scripts are no web browsers: a request a web page makes (it carries an Origin) must
        // not scan or read anything, also not through a DNS name that points here
        if req.headers().contains_key(ORIGIN) {
            self.log_refused("a request from a web page");
            return error(StatusCode::FORBIDDEN, "no access from web pages");
        }
        if !self.authorized(&req) {
            self.log_refused("a request with a wrong or missing token");
            let mut r = error(StatusCode::UNAUTHORIZED, "wrong or missing token");
            r.headers_mut()
                .insert(WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
            return r;
        }
        let path = req.uri().path().trim_end_matches('/').to_owned();
        match (req.method().clone(), path.as_str()) {
            (Method::GET, "/api/v1/status") => json(StatusCode::OK, &self.hub.status()),
            (Method::GET, "/api/v1/profiles") => json(StatusCode::OK, &self.hub.profiles()),
            (Method::GET, "/api/v1/recent") => {
                let hub = self.hub.clone();
                // looks on the disk (a network drive may take a moment)
                match tokio::task::spawn_blocking(move || hub.recent()).await {
                    Ok(list) => json(StatusCode::OK, &list),
                    Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
                }
            }
            (Method::GET, "/api/v1/events") => {
                let (tx, rx) = mpsc::channel(64);
                tokio::spawn(pump(self.hub.subscribe(), tx));
                reply(StatusCode::OK, Stream(rx).boxed(), "text/event-stream")
            }
            (Method::POST, "/api/v1/scan") => self.scan(req).await,
            (Method::POST, "/api/v1/ocr") => self.ocr(req).await,
            (_, "/api/v1/status" | "/api/v1/profiles" | "/api/v1/recent" | "/api/v1/events")
            | (_, "/api/v1/scan" | "/api/v1/ocr") => {
                error(StatusCode::METHOD_NOT_ALLOWED, "method not allowed")
            }
            _ => error(StatusCode::NOT_FOUND, "not found"),
        }
    }

    /// Gives a PDF back searchable: the body is the file, `?language=fra` (more than one: with
    /// commas) reads in that language instead of the ones in the settings.
    async fn ocr(&self, req: Request<Incoming>) -> Response<Body> {
        let languages = match ocr_languages(req.uri().query().unwrap_or("")) {
            Ok(l) => l,
            Err(e) => return error(StatusCode::BAD_REQUEST, &e),
        };
        // waits before the file is taken, so that only one is in memory; few may wait, or they
        // would take all connections
        let Ok(_place) = self.waiting.try_acquire() else {
            let mut r = error(StatusCode::SERVICE_UNAVAILABLE, "busy with other PDFs");
            r.headers_mut()
                .insert(RETRY_AFTER, HeaderValue::from_static("30"));
            return r;
        };
        let turn = self.reading.clone().lock_owned().await;
        let pdf = match body(req, MAX_PDF, PDF_WAIT).await {
            Ok(b) => b,
            Err(r) => return r,
        };
        let started = Instant::now();
        // dropped with this answer when the client hangs up or the service stops
        let stop = Stop(Arc::default());
        let stopped = stop.0.clone();
        let job = tokio::task::spawn_blocking(move || {
            let _turn = turn;
            lectoscan_doc::pdf_ocr::make_searchable(&pdf, languages.as_deref(), &stopped)
        });
        let log = self.hub.core().log();
        match job.await {
            Ok(Ok(d)) => {
                let left = d.pages - d.read - d.had_text;
                log.info(format!(
                    "API: PDF with {} pages: {} read in {:.1} s, {} had text, {left} left alone",
                    d.pages,
                    d.read,
                    started.elapsed().as_secs_f32(),
                    d.had_text,
                ));
                let mut r = reply(StatusCode::OK, full(d.pdf), "application/pdf");
                for (name, n) in [
                    ("lectoscan-pages", d.pages),
                    ("lectoscan-pages-read", d.read),
                    ("lectoscan-pages-with-text", d.had_text),
                ] {
                    r.headers_mut().insert(name, HeaderValue::from(n));
                }
                r
            }
            Ok(Err(e)) => {
                log.warn(format!("API: PDF not read: {e}"));
                let status = match e {
                    PdfOcrError::NoTextRecognition => StatusCode::SERVICE_UNAVAILABLE,
                    _ => StatusCode::UNPROCESSABLE_ENTITY,
                };
                error(status, &e.to_string())
            }
            Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
        }
    }

    async fn scan(&self, req: Request<Incoming>) -> Response<Body> {
        let body = match body(req, MAX_BODY, CLIENT_WAIT).await {
            Ok(b) => b,
            Err(r) => return r,
        };
        let asked = match scan_request(&body) {
            Ok(p) => p,
            Err(e) => return error(StatusCode::BAD_REQUEST, &e),
        };
        let Some(profile) = self.hub.find_profile(&asked) else {
            return error(StatusCode::NOT_FOUND, &Refused::UnknownProfile.message());
        };
        self.hub
            .core()
            .log()
            .info("API: scan asked for by a script");
        // its own task: a client that hangs up does not cut the scan or its saving short
        let hub = self.hub.clone();
        let job =
            tokio::spawn(async move { hub.scan(Job::Profile(profile.id), Source::Api).await });
        match job.await {
            Ok(Ok(o)) if !o.documents.is_empty() => json(StatusCode::OK, &o),
            // nothing scanned: no paper, the scanner asleep or held by another program
            Ok(Ok(o)) => json(StatusCode::SERVICE_UNAVAILABLE, &o),
            Ok(Err(r @ Refused::Busy)) => error(StatusCode::CONFLICT, &r.message()),
            Ok(Err(r @ Refused::UnknownProfile)) => error(StatusCode::NOT_FOUND, &r.message()),
            Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
        }
    }
}

/// Serves `site` on `listener` until `stop` turns true; open connections end with it.
async fn serve(listener: TcpListener, site: Arc<Site>, mut stop: watch::Receiver<bool>) {
    let mut conns = JoinSet::new();
    loop {
        tokio::select! {
            _ = stop.wait_for(|s| *s) => break,
            Some(_) = conns.join_next(), if !conns.is_empty() => {}
            accepted = listener.accept(), if conns.len() < MAX_CONNECTIONS => {
                let Ok((stream, _peer)) = accepted else {
                    continue;
                };
                let site = site.clone();
                conns.spawn(async move {
                    let svc = hyper::service::service_fn(move |req| {
                        let site = site.clone();
                        async move { Ok::<_, Infallible>(site.handle(req).await) }
                    });
                    let _ = hyper::server::conn::http1::Builder::new()
                        .timer(TokioTimer::new())
                        .header_read_timeout(CLIENT_WAIT)
                        .keep_alive(true)
                        .serve_connection(TokioIo::new(stream), svc)
                        .await;
                });
            }
        }
    }
    conns.shutdown().await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bearer_tokens_are_read_from_the_header() {
        assert_eq!(bearer(b"Bearer abc"), Some(&b"abc"[..]));
        assert_eq!(bearer(b"bearer  abc "), Some(&b"abc"[..]));
        assert_eq!(bearer(b"Basic abc"), None);
        assert_eq!(bearer(b"Bearer"), None);
    }

    #[test]
    fn scan_requests_name_a_profile_or_none() {
        assert_eq!(scan_request(b"").unwrap(), "");
        assert_eq!(
            scan_request(
                b" 
"
            )
            .unwrap(),
            ""
        );
        assert_eq!(scan_request(b"{}").unwrap(), "");
        assert_eq!(scan_request(br#"{"profile": "Belege"}"#).unwrap(), "Belege");
        assert!(scan_request(br#"{"profile": "a", "folder": "/tmp"}"#).is_err());
        assert!(scan_request(b"[1]").is_err());
        assert!(scan_request(b"{\"profile\": 7}").is_err());
    }

    #[test]
    fn events_are_written_as_server_sent_events() {
        let e = Event::Page { done: 1, total: 2 };
        assert_eq!(
            sse(&e),
            "event: page\ndata: {\"type\":\"page\",\"done\":1,\"total\":2}\n\n"
        );
    }
}
