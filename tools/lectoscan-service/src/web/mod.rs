//! The web interface: a small page to pair, scan, look at the recent scans, and change profiles
//! and settings from a browser on the local network. Its own server and its own password; the
//! API for scripts ([`lectoscan_automation::api`]) stays closed to browsers.
//!
//! What keeps others out: only addresses of the local network are answered, everything but the
//! page itself needs a signed-in browser (see [`auth`]), and a request that changes something
//! must come from this page (its `Origin` is this host). It speaks plain HTTP: over the internet
//! only through a VPN or a proxy with HTTPS.

pub mod auth;
mod draft;
pub mod profile;
mod zip;

use std::convert::Infallible;
use std::future::Future;
use std::net::{IpAddr, Ipv4Addr};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use http_body_util::combinators::BoxBody;
use http_body_util::{BodyExt, Full, Limited};
use hyper::body::{Bytes, Incoming};
use hyper::header::{self, HeaderMap, HeaderName, HeaderValue};
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::{TokioIo, TokioTimer};
use lectoscan_app::core::{Connection, Core, NewSecrets};
use lectoscan_app::diag::Secret;
use lectoscan_app::history::Entry;
use lectoscan_app::i18n::{self, Lang, t, tf};
use lectoscan_app::pdf_text::{self, MAX_PDF, PDF_WAIT};
use lectoscan_app::profiles::{Destination, Profile};
use lectoscan_app::push::{self, Push};
use lectoscan_app::settings::{Language, SanePaper, SaneScanner, Settings};
use lectoscan_app::split::clean_name;
use lectoscan_automation::hub::CanCancel;
use lectoscan_automation::{Event, Hub, Job, Source};
use lectoscan_doc::pdf_view;
use lectoscan_escl::server::{is_local, listen};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use tokio::net::TcpListener;
use tokio::sync::{broadcast, watch};
use tokio::task::{JoinHandle, JoinSet};

use crate::config;
use auth::{Access, Denied};
use draft::{Drafts, Leaf};

/// The port unless another is set.
pub const DEFAULT_PORT: u16 = 8766;

const MAX_BODY: usize = 64 * 1024;
const CLIENT_WAIT: Duration = Duration::from_secs(20);
const MAX_CONNECTIONS: usize = 64;
/// The longest side of a page in the preview.
const PREVIEW_SIDE: u32 = 1600;
/// The same for the small pages before saving.
const SMALL_SIDE: u32 = 700;
/// A scan waiting to be looked at is saved when no browser shows it for this long.
pub const REVIEW_WAIT: Duration = Duration::from_secs(10 * 60);
const LOG_LINES: usize = 200;
const COOKIE: &str = "lectoscan_web";

const INDEX: &str = include_str!("ui/index.html");
const SCRIPT: &str = include_str!("ui/app.js");
const STYLE: &str = include_str!("ui/app.css");
const ICON: &str = include_str!("ui/icon.svg");

/// How the web interface runs.
#[derive(Debug, Clone)]
pub struct Config {
    /// Only on this address; `None`: on every address of this machine.
    pub bind: Option<IpAddr>,
    /// The port; 0 takes a free one.
    pub port: u16,
    /// Answer addresses outside the local network too.
    pub any_source: bool,
    /// The folder the profiles save into; the page only chooses folders below it.
    pub scans: PathBuf,
    /// The secrets file (see [`config::keep_profile_secrets`]).
    pub secrets: PathBuf,
    /// The scanner's address was given at the start and cannot be changed here.
    pub ip_fixed: bool,
    /// See [`REVIEW_WAIT`].
    pub review_wait: Duration,
}

/// The parts of the service the settings page switches.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Switches {
    /// `auto`, `paddle` or `tesseract`.
    pub ocr: String,
    /// Chosen at the start (option or environment): not changeable here.
    pub ocr_fixed: bool,
    pub airscan: bool,
    pub airscan_fixed: bool,
}

/// What [`Host::switch`] returns.
pub type SwitchFuture<'a> = Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'a>>;

/// The service around the page.
pub trait Host: Send + Sync {
    fn switches(&self) -> Switches;
    /// Switches what differs from now, at once and for the next start.
    fn switch<'a>(&'a self, ocr: &'a str, airscan: bool) -> SwitchFuture<'a>;
}

/// A running web interface.
pub struct Running {
    pub port: u16,
    site: Arc<Site>,
    stop: watch::Sender<bool>,
    task: JoinHandle<()>,
}

impl Running {
    /// The code for choosing the password, while none is chosen.
    pub fn code(&self) -> Option<String> {
        self.site.access.code()
    }

    /// Stops serving. A scan it started is still saved, also one waiting to be looked at, and a
    /// pairing finished.
    pub async fn stop(self) {
        let _ = self.stop.send(true);
        let _ = self.task.await;
        let work = self.site.work.clone().lock_owned().await;
        if self.site.save_draft(None, None, work) {
            self.site
                .core()
                .log()
                .info("web interface: stopping, saving the scan that waited to be looked at");
            drop(self.site.work.lock().await);
        }
        let _ = self.site.pairing.lock().await;
    }
}

/// The scan running now and how the last one ended.
#[derive(Debug, Clone, Default, Serialize)]
struct Live {
    /// The scanner feeds or the pages are prepared, or the pages looked at are being saved.
    running: bool,
    /// Scans that are saved behind: the next one may start.
    behind: usize,
    /// Scans begun and not over yet: how they ended is told together.
    #[serde(skip)]
    open: usize,
    /// The pages looked at are being saved.
    saving: bool,
    done: usize,
    total: usize,
    /// The scan that can be cancelled.
    cancel: Option<CanCancel>,
    /// Counts the scans ended, so the page notices the next one.
    ended: u64,
    error: Option<String>,
    saved: Vec<String>,
}

impl Live {
    fn take(&mut self, e: Event) {
        match e {
            Event::ScanStarted { .. } => self.begin(),
            Event::Page { done, total } => (self.done, self.total) = (done, total),
            Event::Saved(d) => self.saved.push(d.name),
            Event::ScanFailed { message, .. } => self.error = Some(message),
            Event::ScanFinished { .. } => self.end(),
        }
    }

    fn begin(&mut self) {
        (self.done, self.total) = (0, 0);
        if self.open == 0 {
            self.error = None;
            self.saved.clear();
        }
        self.open += 1;
    }

    fn end(&mut self) {
        self.open = self.open.saturating_sub(1);
        self.ended += 1;
    }
}

struct Site {
    hub: Arc<Hub>,
    host: Arc<dyn Host>,
    access: Access,
    cfg: Config,
    live: Arc<Mutex<Live>>,
    /// Held while pairing.
    pairing: Arc<tokio::sync::Mutex<()>>,
    /// Held by a scan from the page until it is saved or waits as a draft.
    work: Arc<tokio::sync::Mutex<()>>,
    drafts: Arc<Drafts>,
    /// The scanners of other makers the last search or a typed address gave: only they can be
    /// chosen.
    others: Mutex<Vec<SaneScanner>>,
    /// How many pages are made smaller at a time.
    decoding: tokio::sync::Semaphore,
}

type Work = tokio::sync::OwnedMutexGuard<()>;
type Body = BoxBody<Bytes, std::io::Error>;
type Reply = Result<Response<Body>, (StatusCode, String)>;

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// Starts the web interface. The password's hash is in `dir`.
pub async fn start(
    hub: Arc<Hub>,
    host: Arc<dyn Host>,
    dir: &Path,
    cfg: Config,
) -> Result<Running, String> {
    let access = Access::load(dir)?;
    let listener = listen(cfg.bind, cfg.port).map_err(|e| format!("port {}: {e}", cfg.port))?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let site = Arc::new(Site {
        hub,
        host,
        access,
        cfg,
        live: Arc::default(),
        pairing: Arc::default(),
        work: Arc::default(),
        drafts: Arc::default(),
        others: Mutex::default(),
        decoding: tokio::sync::Semaphore::new(2),
    });
    let (stop, rx) = watch::channel(false);
    let task = tokio::spawn(serve(listener, site.clone(), rx));
    Ok(Running {
        port,
        site,
        stop,
        task,
    })
}

fn reply(status: StatusCode, body: impl Into<Bytes>, kind: &'static str) -> Response<Body> {
    let body = Full::new(body.into()).map_err(|never| match never {});
    let mut r = Response::new(body.boxed());
    *r.status_mut() = status;
    for (k, v) in [
        (header::CONTENT_TYPE, kind),
        (header::CACHE_CONTROL, "no-store"),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::REFERRER_POLICY, "no-referrer"),
        (header::X_FRAME_OPTIONS, "DENY"),
        (
            HeaderName::from_static("cross-origin-resource-policy"),
            "same-origin",
        ),
        (
            header::CONTENT_SECURITY_POLICY,
            "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self'; \
             connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'",
        ),
    ] {
        r.headers_mut().insert(k, HeaderValue::from_static(v));
    }
    r
}

fn json(v: &(impl Serialize + ?Sized)) -> Reply {
    let text = serde_json::to_vec(v).map_err(broken)?;
    Ok(reply(StatusCode::OK, text, "application/json"))
}

fn error(status: StatusCode, message: &str) -> Response<Body> {
    let text = json!({ "error": message }).to_string();
    reply(status, text, "application/json")
}

fn broken(e: impl std::fmt::Display) -> (StatusCode, String) {
    (StatusCode::INTERNAL_SERVER_ERROR, e.to_string())
}

fn refused(e: String) -> (StatusCode, String) {
    (StatusCode::UNPROCESSABLE_ENTITY, e)
}

fn missing() -> (StatusCode, String) {
    (StatusCode::NOT_FOUND, t("recent.gone"))
}

fn text_of(h: &HeaderMap, name: HeaderName) -> Option<&str> {
    h.get(name)?.to_str().ok()
}

/// Whether a request that changes something comes from this page: the browser says so, or its
/// `Origin` names the host asked. A program that is no browser sends neither.
fn from_this_page(h: &HeaderMap) -> bool {
    match text_of(h, HeaderName::from_static("sec-fetch-site")) {
        Some(site) => return site == "same-origin",
        None if !h.contains_key(header::ORIGIN) => return true,
        None => {}
    }
    let origin = text_of(h, header::ORIGIN)
        .and_then(|o| o.split_once("://"))
        .map(|(_, host)| host);
    origin.is_some() && origin == text_of(h, header::HOST)
}

/// The session in the cookies.
fn session(h: &HeaderMap) -> Option<&str> {
    h.get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .find_map(|c| c.trim().strip_prefix(COOKIE)?.strip_prefix('='))
}

fn with_session(mut r: Response<Body>, token: &str) -> Response<Body> {
    let age = if token.is_empty() { 0 } else { 30 * 24 * 3600 };
    let c = format!("{COOKIE}={token}; Path=/; HttpOnly; SameSite=Strict; Max-Age={age}");
    if let Ok(v) = HeaderValue::from_str(&c) {
        r.headers_mut().insert(header::SET_COOKIE, v);
    }
    r
}

/// The language a browser asks for first.
fn asked_language(h: &HeaderMap) -> Option<Lang> {
    let first = text_of(h, header::ACCEPT_LANGUAGE)?.split(',').next()?;
    Some(i18n::from_locale(Some(first.trim())))
}

/// The texts the page uses.
fn strings(lang: Lang) -> &'static Map<String, Value> {
    static ALL: OnceLock<Vec<Map<String, Value>>> = OnceLock::new();
    let all = ALL.get_or_init(|| {
        let used = |lang: &Lang| {
            let mut all = i18n::strings(*lang);
            all.retain(|k, _| {
                SCRIPT.contains(&format!("'{k}'")) || INDEX.contains(&format!("=\"{k}\""))
            });
            all
        };
        Lang::ALL.iter().map(used).collect()
    });
    &all[lang as usize]
}

/// A file name for `Content-Disposition` (RFC 5987): everything but letters, digits and `.-_`
/// percent-encoded.
fn attachment(name: &str) -> String {
    let mut s = String::from("attachment; filename*=UTF-8''");
    for b in name.bytes() {
        if b.is_ascii_alphanumeric() || b".-_".contains(&b) {
            s.push(char::from(b));
        } else {
            s.push_str(&format!("%{b:02X}"));
        }
    }
    s
}

fn is_pdf(p: &Path) -> bool {
    p.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
}

/// The content `data` of `file` to be saved as `name`.
fn download(file: &Path, name: &str, data: Vec<u8>) -> Reply {
    let kind = if is_pdf(file) {
        "application/pdf"
    } else {
        "image/jpeg"
    };
    let mut r = reply(StatusCode::OK, data, kind);
    r.headers_mut().insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_str(&attachment(name)).map_err(broken)?,
    );
    Ok(r)
}

/// Page `page` (from 0) of `e` as a JPEG for the preview; `None` when there is none to show.
fn preview(e: &Entry, page: usize) -> Option<Vec<u8>> {
    let first = e.files.first()?;
    let img = if is_pdf(first) {
        let pdf = std::fs::read(first).ok()?;
        pdf_view::View::open(&pdf)?.page(page, PREVIEW_SIDE)?
    } else {
        let jpeg = std::fs::read(e.files.get(page)?).ok()?;
        let img = lectoscan_doc::page::decode(&jpeg).ok()?;
        pdf_view::shrink(img, PREVIEW_SIDE)
    };
    lectoscan_doc::page::encode_rgb(&img, 82).ok()
}

/// Lets `core` connect anew, as after a changed address.
async fn reconnect(core: &Core) -> Connection {
    core.shutdown().await;
    core.connect().await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SetupForm {
    code: String,
    password: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LoginForm {
    password: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PasswordForm {
    old: String,
    new: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ScanForm {
    profile: String,
    /// Show the pages before saving them.
    #[serde(default)]
    review: bool,
    /// These are the backs of the stack scanned last.
    #[serde(default)]
    backs: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CancelForm {
    /// Of `live.cancel` in the state: a click that comes late never ends the next scan.
    id: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SaveForm {
    /// Empty: as the profile's pattern says.
    #[serde(default)]
    name: String,
    /// The state of the pages the browser shows.
    version: Option<u64>,
}

/// A profile with the secrets typed with it.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProfileForm {
    profile: profile::Form,
    #[serde(default)]
    secrets: profile::Secrets,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CheckForm {
    what: Place,
    profile: profile::Form,
    #[serde(default)]
    secrets: profile::Secrets,
}

#[derive(Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Place {
    Paperless,
    Webdav,
    S3,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct PairForm {
    #[serde(default)]
    password: String,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct SearchForm {
    /// Ask at this address instead of searching.
    #[serde(default)]
    address: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OtherForm {
    /// One of the list, or empty for a ScanSnap.
    name: String,
    paper: SanePaper,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SettingsForm {
    ip: String,
    use_scanner: String,
    language: Lang2,
    ocr: String,
    airscan: bool,
}

/// A profile by its id.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct IdForm {
    id: String,
}

/// The notifications; an empty `token` leaves the stored secret as it is.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PushForm {
    push: Push,
    token: String,
}

#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "lowercase")]
enum Lang2 {
    De,
    En,
    Fr,
    Es,
    It,
}

/// Reads a body of at most `most` bytes that comes within `wait`.
async fn bytes(
    req: Request<Incoming>,
    most: usize,
    wait: Duration,
) -> Result<Bytes, (StatusCode, String)> {
    let read = Limited::new(req.into_body(), most).collect();
    match tokio::time::timeout(wait, read).await {
        Ok(Ok(b)) => Ok(b.to_bytes()),
        Ok(Err(_)) => Err((StatusCode::PAYLOAD_TOO_LARGE, "too large".into())),
        Err(_) => Err((StatusCode::REQUEST_TIMEOUT, "too slow".into())),
    }
}

/// Reads a JSON body.
async fn body<T: DeserializeOwned>(req: Request<Incoming>) -> Result<T, (StatusCode, String)> {
    let bytes = bytes(req, MAX_BODY, CLIENT_WAIT).await?;
    serde_json::from_slice(&bytes).map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))
}

fn denied(d: Denied) -> (StatusCode, String) {
    let status = match d {
        Denied::Wait => StatusCode::TOO_MANY_REQUESTS,
        Denied::Wrong(_) => StatusCode::FORBIDDEN,
        Denied::Unusable(_) => StatusCode::UNPROCESSABLE_ENTITY,
    };
    (status, d.message())
}

impl Site {
    fn core(&self) -> &Arc<Core> {
        self.hub.core()
    }

    async fn handle(self: Arc<Self>, req: Request<Incoming>, ip: IpAddr) -> Response<Body> {
        match self.answer(req, ip).await {
            Ok(r) => r,
            Err((status, message)) => error(status, &message),
        }
    }

    async fn answer(self: &Arc<Self>, req: Request<Incoming>, ip: IpAddr) -> Reply {
        let path = req.uri().path().to_owned();
        let get = req.method() == Method::GET;
        if !get && !from_this_page(req.headers()) {
            return Err((StatusCode::FORBIDDEN, "not from this page".into()));
        }
        if !get || path == "/" {
            // somebody is there; an open page alone, which asks all the time, says nothing
            self.core().wake();
        }
        let file = |b: &'static str, kind| Ok(reply(StatusCode::OK, b, kind));
        match (get, path.as_str()) {
            (true, "/") => return file(INDEX, "text/html; charset=utf-8"),
            (true, "/app.js") => return file(SCRIPT, "text/javascript; charset=utf-8"),
            (true, "/app.css") => return file(STYLE, "text/css; charset=utf-8"),
            (true, "/icon.svg") => return file(ICON, "image/svg+xml"),
            (true, "/api/start") => return self.start_info(req.headers()),
            (false, "/api/setup") => {
                let lang = asked_language(req.headers());
                let f: SetupForm = body(req).await?;
                let token = self
                    .access
                    .setup(ip, &f.code, &f.password)
                    .await
                    .map_err(denied)?;
                self.core().log().info("web interface: password chosen");
                self.first_language(lang);
                return Ok(with_session(json(&json!({}))?, &token));
            }
            (false, "/api/login") => {
                let f: LoginForm = body(req).await?;
                let r = self.access.login(ip, &f.password).await;
                if matches!(r, Err(Denied::Wrong(_))) {
                    self.core().log().warn("web interface: wrong password");
                }
                return Ok(with_session(json(&json!({}))?, &r.map_err(denied)?));
            }
            _ => {}
        }
        let token = session(req.headers()).unwrap_or_default().to_owned();
        if !self.access.signed_in(&token) {
            return Err((StatusCode::UNAUTHORIZED, "sign in".into()));
        }
        let core = self.core().clone();
        match (req.method().as_str(), path.as_str()) {
            ("POST", "/api/logout") => {
                self.access.logout(&token);
                Ok(with_session(json(&json!({}))?, ""))
            }
            ("POST", "/api/password") => {
                let f: PasswordForm = body(req).await?;
                let r = self.access.change(ip, &f.old, &f.new).await;
                let token = r.map_err(denied)?;
                core.log().info("web interface: password changed");
                Ok(with_session(json(&json!({}))?, &token))
            }
            ("GET", "/api/state") => json(&self.state()),
            ("POST", "/api/scan") => {
                let f: ScanForm = body(req).await?;
                self.scan(f)
            }
            ("POST", "/api/ocr") => self.pdf_text(req).await,
            ("POST", "/api/rescued") => {
                self.hub.set_rescued(Default::default());
                json(&json!({}))
            }
            ("POST", p) if p.starts_with("/api/unsent/") => {
                match core.unsent_now(&p["/api/unsent/".len()..]) {
                    true => json(&json!({})),
                    false => Err((StatusCode::NOT_FOUND, t("unsent.gone"))),
                }
            }
            ("DELETE", p) if p.starts_with("/api/unsent/") => {
                match core.unsent_drop(&p["/api/unsent/".len()..]) {
                    true => json(&json!({})),
                    false => Err((StatusCode::NOT_FOUND, t("unsent.gone"))),
                }
            }
            ("GET", p) if p.starts_with("/api/unsent/") => {
                // only a file that waits, never a path from the browser
                let gone = || (StatusCode::NOT_FOUND, t("unsent.gone"));
                let (file, name) = core
                    .unsent_file(&p["/api/unsent/".len()..])
                    .ok_or_else(gone)?;
                let data = tokio::fs::read(&file).await.map_err(|_| gone())?;
                download(&file, &name, data)
            }
            ("POST", "/api/scan/cancel") => {
                let f: CancelForm = body(req).await?;
                // one that is over already is no error: its pages are there
                json(&json!({ "cancelled": self.hub.cancel(f.id) }))
            }
            ("GET", "/api/draft") => self.draft(),
            ("POST", "/api/draft") => {
                let leaves: Vec<Leaf> = body(req).await?;
                if self.drafts.change(leaves) {
                    self.drafts.keep(&core);
                    self.draft()
                } else {
                    Err((StatusCode::CONFLICT, t("web.review_gone")))
                }
            }
            ("DELETE", "/api/draft") => {
                let seen = req.uri().query().and_then(|q| q.strip_prefix("version="));
                let seen = seen.map(|v| v.parse().unwrap_or(0));
                let d = self.drafts.take(seen);
                if d.is_none() && self.drafts.look().is_some() {
                    return Err((StatusCode::CONFLICT, t("web.review_gone")));
                }
                if let Some(d) = d {
                    let ids: Vec<u64> = d.leaves.iter().map(|l| l.id).collect();
                    core.discard(&ids);
                    core.log().info(format!(
                        "web interface: {} pages thrown away before saving",
                        ids.len()
                    ));
                }
                json(&json!({}))
            }
            ("POST", "/api/draft/save") => {
                let f: SaveForm = body(req).await?;
                let Ok(work) = self.work.clone().try_lock_owned() else {
                    return Err((StatusCode::CONFLICT, t("error.scan_running")));
                };
                if self.drafts.with(|d| d.order().is_empty()) == Some(true) {
                    return Err(refused(t("web.review_empty")));
                }
                if !self.save_draft(clean_name(&f.name), f.version, work) {
                    return Err((StatusCode::CONFLICT, t("web.review_gone")));
                }
                json(&json!({}))
            }
            ("GET", p) if p.starts_with("/api/draft/page/") => self.draft_page(p).await,
            ("GET", "/api/documents") => {
                let list = tokio::task::spawn_blocking(move || {
                    let show = |v: &lectoscan_app::history::View| {
                        json!({
                            "id": v.entry.id,
                            "name": v.name,
                            "pages": v.entry.pages,
                            "time": v.entry.time,
                            "profile": v.entry.profile_name,
                            "files": if v.missing { 0 } else { v.entry.files.len() },
                            "missing": v.missing,
                        })
                    };
                    core.recent().iter().map(show).collect::<Vec<_>>()
                });
                json(&list.await.map_err(broken)?)
            }
            ("GET", p) if p.starts_with("/api/documents/zip/") => {
                self.zip(&p["/api/documents/zip/".len()..]).await
            }
            ("GET", p) if p.starts_with("/api/documents/") => self.document(p).await,
            ("DELETE", p) if p.starts_with("/api/documents/") => {
                let id = p["/api/documents/".len()..]
                    .parse()
                    .map_err(|_| missing())?;
                let remove = |f: &Path| std::fs::remove_file(f).map_err(|e| e.to_string());
                tokio::task::spawn_blocking(move || core.recent_delete(id, remove))
                    .await
                    .map_err(broken)?
                    .map_err(refused)?;
                json(&json!({}))
            }
            ("GET", "/api/profiles") => self.profiles(),
            ("POST", "/api/profiles") => {
                let f: ProfileForm = body(req).await?;
                self.save_profile(&f)
            }
            ("POST", "/api/check") => {
                let f: CheckForm = body(req).await?;
                self.check(&f).await
            }
            ("DELETE", p) if p.starts_with("/api/profiles/") => {
                let id = &p["/api/profiles/".len()..];
                let before = core.settings();
                let gone = before.profiles.iter().find(|p| p.id == id);
                core.delete_profile(id).map_err(refused)?;
                if let Some(p) = gone {
                    let mut none = SECRET_NAMES.map(|name| (name, None)).to_vec();
                    none.push(("pdf_password", None));
                    self.keep_secrets(&before, p).map_err(refused)?;
                    config::store_profile_secrets(&self.cfg.secrets, &p.id, &none)
                        .map_err(refused)?;
                }
                self.profiles()
            }
            ("POST", "/api/profiles/active") => {
                let f: IdForm = body(req).await?;
                core.select_profile(&f.id).map_err(refused)?;
                self.profiles()
            }
            ("GET", "/api/settings") => self.settings(),
            ("POST", "/api/settings") => {
                let f: SettingsForm = body(req).await?;
                self.save_settings(f).await
            }
            ("GET", "/api/push") => self.push(),
            ("POST", "/api/push") => {
                let f: PushForm = body(req).await?;
                // the file first: what cannot be kept is not used until the next start either
                config::try_secrets(&self.cfg.secrets).map_err(refused)?;
                let token = push::save(&core, f.push, Some(&f.token)).map_err(refused)?;
                config::store_push_token(&self.cfg.secrets, token.as_deref()).map_err(refused)?;
                self.push()
            }
            ("POST", "/api/push/test") => {
                let f: PushForm = body(req).await?;
                push::test(&core, f.push, Some(&f.token))
                    .await
                    .map_err(refused)?;
                json(&json!({}))
            }
            ("GET", "/api/diagnostics") => {
                let env = lectoscan_app::diag::Environment {
                    os: lectoscan_app::diag::os_description(),
                    webview: Some("none, the service".into()),
                };
                let text = core.diagnostics(&env).into_bytes();
                let day = lectoscan_app::diag::today();
                let name = tf("dialog.diag_file_name", &[("date", &day)]);
                let mut r = reply(StatusCode::OK, text, "text/plain; charset=utf-8");
                r.headers_mut().insert(
                    header::CONTENT_DISPOSITION,
                    HeaderValue::from_str(&attachment(&name)).map_err(broken)?,
                );
                Ok(r)
            }
            ("GET", "/api/log") => {
                let lines = core.log().lines();
                json(&lines[lines.len().saturating_sub(LOG_LINES)..])
            }
            ("POST", "/api/connect") => {
                let c = if core.is_scanning() {
                    core.last_connection().unwrap_or(Connection::Connected)
                } else {
                    reconnect(&core).await
                };
                json(&json!({
                    "ok": matches!(c, Connection::Connected | Connection::ProfileMissing),
                    "text": core.connection_text(&c),
                }))
            }
            ("GET", "/api/pair") => self.pair_info().await,
            ("POST", "/api/pair") => {
                let f: PairForm = body(req).await?;
                self.pair(f).await
            }
            ("GET", "/api/others") => self.others(),
            ("POST", "/api/others/search") => {
                let f: SearchForm = body(req).await?;
                let found = match f.address.trim() {
                    "" => lectoscan_app::core::sane_scanners().await,
                    a => lectoscan_app::core::network_scanner_at(a)
                        .await
                        .map(|s| vec![s]),
                };
                *lock(&self.others) = found.map_err(refused)?;
                self.others()
            }
            ("POST", "/api/others") => {
                let f: OtherForm = body(req).await?;
                self.choose_other(f).await
            }
            _ => Err((StatusCode::NOT_FOUND, "not found".into())),
        }
    }

    /// The scanners of other makers to choose from; the one in use is always among them.
    fn others(&self) -> Reply {
        let s = self.core().settings();
        let mut list = lock(&self.others).clone();
        if let Some(c) = &s.sane
            && !list.iter().any(|f| f.name == c.name)
        {
            list.insert(0, c.clone());
        }
        json(&json!({
            "list": list,
            "chosen": s.sane.map(|c| c.name).unwrap_or_default(),
            "paper": s.sane_paper,
        }))
    }

    async fn choose_other(&self, f: OtherForm) -> Reply {
        let core = self.core();
        let now = core.settings();
        let chosen = now.sane.clone().map(|c| c.name).unwrap_or_default();
        if f.paper != now.sane_paper {
            core.set_sane_paper(f.paper).await.map_err(refused)?;
        }
        if f.name != chosen {
            let choice = match f.name.as_str() {
                "" => None,
                name => {
                    let list = lock(&self.others);
                    let found = list.iter().find(|s| s.name == name).cloned();
                    Some(found.ok_or_else(|| refused(t("sane.none")))?)
                }
            };
            // the service's loop connects to it
            core.choose_sane(choice).await.map_err(refused)?;
        }
        self.others()
    }

    fn start_info(&self, h: &HeaderMap) -> Reply {
        let state = if !self.access.has_password() {
            "setup"
        } else if session(h).is_some_and(|s| self.access.signed_in(s)) {
            "in"
        } else {
            "login"
        };
        let lang = match self.core().settings().language {
            Language::Auto => asked_language(h).unwrap_or_else(i18n::language),
            set => set.resolve(),
        };
        json(&json!({
            "state": state,
            "lang": lang.code(),
            "strings": strings(lang),
            "min_password": auth::MIN_PASSWORD,
        }))
    }

    /// The first opening also chooses the language, unless the settings already say one.
    fn first_language(&self, asked: Option<Lang>) {
        let mut s = self.core().settings();
        let Some(lang) = asked.filter(|_| s.language == Language::Auto) else {
            return;
        };
        config::translate_first(&mut s, &self.cfg.scans, i18n::language(), lang);
        s.language = language(lang);
        match self.core().set_settings(s) {
            Ok(()) => i18n::set_language(lang),
            Err(e) => self.core().log().warn(format!("web interface: {e}")),
        }
    }

    /// Gives a PDF back with its text (see [`lectoscan_app::pdf_text`]); the headers say how many
    /// pages it has, had text and got some. Leaving the page stops it.
    async fn pdf_text(&self, req: Request<Incoming>) -> Reply {
        let core = self.core();
        // one is read at a time, the others wait before their file is taken
        let turn = core.pdf_text().turn().await;
        let turn = turn.ok_or_else(|| (StatusCode::CONFLICT, t("pdf_text.error.busy")))?;
        let pdf = bytes(req, MAX_PDF, PDF_WAIT).await.map_err(|(s, why)| {
            let too_large = s == StatusCode::PAYLOAD_TOO_LARGE;
            (
                s,
                if too_large {
                    t("pdf_text.error.too_large")
                } else {
                    why
                },
            )
        })?;
        let started = Instant::now();
        let d = turn.read(pdf, None).await.map_err(|e| {
            core.log().warn(format!("web interface: PDF not read: {e}"));
            refused(pdf_text::message(e))
        })?;
        let line = pdf_text::log_line(&d, started.elapsed());
        core.log().info(format!("web interface: {line}"));
        let mut r = reply(StatusCode::OK, d.pdf, "application/pdf");
        for (name, n) in [
            ("lectoscan-pages", d.pages),
            ("lectoscan-pages-with-text", d.had_text),
            ("lectoscan-pages-added", d.added),
        ] {
            r.headers_mut().insert(name, HeaderValue::from(n));
        }
        Ok(r)
    }

    fn state(&self) -> Value {
        let core = self.core();
        let status = self.hub.status();
        let mut live = lock(&self.live).clone();
        // a phone scanning over AirScan is no scan of the hub
        live.running = live.saving || self.hub.is_scanning() || status.scanning;
        live.behind = self.hub.saving();
        live.cancel = self.hub.can_cancel();
        let draft = self.drafts.look();
        json!({
            "connection": status.connection,
            "connected": status.connected,
            "text": core.last_connection().map(|c| core.connection_text(&c)),
            "rival": core.usb_rival(),
            "model": core.model().map(|m| m.name),
            "paper": status.paper,
            "glass": core.on_glass(),
            "one_side": core.one_side() && !self.drafts.last().is_empty(),
            "paired": core.is_set_up(),
            "last": status.last_scan.map(|d| d.id),
            "live": live,
            "draft": draft,
            "rescued": self.hub.rescued(),
            "unsent": core.unsent(),
        })
    }

    fn scan(self: &Arc<Self>, f: ScanForm) -> Reply {
        let core = self.core();
        // more pages for the waiting scan are scanned as its first ones
        let waiting = self.drafts.with(|d| d.result.profile.clone());
        let id = match waiting {
            Some(id) if f.review => core.bound_profile(&id).0.id,
            _ => f.profile,
        };
        let id = id.as_str();
        let work = self.work.clone().try_lock_owned();
        let Ok(work) = work else {
            return Err((StatusCode::CONFLICT, t("error.scan_running")));
        };
        if core.is_scanning() {
            return Err((StatusCode::CONFLICT, t("error.scan_running")));
        }
        if !core.settings().profiles.iter().any(|p| p.id == id) {
            return Err((StatusCode::NOT_FOUND, t("profiles.gone")));
        }
        core.log().info("web interface: scan asked for");
        // its own task: closing the browser does not cut the scan or its saving short
        let (hub, id) = (self.hub.clone(), id.to_owned());
        let site = self.clone();
        tokio::spawn(async move {
            let _work = work;
            let Ok(r) = hub.scan_only(Job::Profile(id), Source::Web).await else {
                return;
            };
            if r.pages.is_empty() {
                // only tells why
                hub.save_scan(r, Source::Web).await;
                return;
            }
            // a page on the glass is rarely all: it waits for the next one, and fronts for their
            // backs when the profile wants both sides
            let both = hub.core().one_side() && hub.core().bound_profile(&r.profile).0.duplex;
            if !f.review && !hub.core().on_glass() && !both {
                hub.save_behind(r, Source::Web).await;
                return;
            }
            let drop_blank = hub.core().bound_profile(&r.profile).0.drop_blank;
            let mut error = r.error.clone();
            let fronts = if f.backs {
                site.drafts.last()
            } else {
                Vec::new()
            };
            let backs: Vec<u64> = r.pages.iter().map(|p| p.id).collect();
            site.drafts.add(r, drop_blank);
            if f.backs {
                match hub.core().pair_backs(&fronts, &backs) {
                    Some(order) => site.drafts.sort_in(&order),
                    None => {
                        let n = |v: &[u64]| v.len().to_string();
                        let said = [("fronts", n(&fronts)), ("backs", n(&backs))];
                        let said = said.each_ref().map(|(k, v)| (*k, v.as_str()));
                        error = error.or_else(|| Some(tf("scan.backs_differ", &said)));
                    }
                }
            }
            site.drafts.keep(hub.core());
            let mut live = lock(&site.live);
            live.end();
            // one of a scan saved behind meanwhile stays
            live.error = error.or(live.error.take());
        });
        json(&json!({}))
    }

    /// The scan waiting to be looked at.
    fn draft(&self) -> Reply {
        let core = self.core();
        let look = self.drafts.with(|d| {
            let pages: Vec<u64> = d.order().iter().map(|(id, _)| *id).collect();
            (d.result.profile.clone(), d.leaves.clone(), pages)
        });
        let Some((id, leaves, pages)) = look else {
            return json(&Value::Null);
        };
        let p = core.bound_profile(&id).0;
        json(&json!({
            "version": self.drafts.look(),
            "profile": p.name,
            "leaves": leaves,
            // each document of the automatic profile gets its own
            "name": (!p.automatic).then(|| core.suggested_name_for(&p, &pages)),
            "documents": core.part_sizes_for(&p, &pages).len(),
        }))
    }

    /// `/api/draft/page/<id>` and `/api/draft/page/<id>/large`: a page as scanned, not turned.
    async fn draft_page(&self, path: &str) -> Reply {
        let mut parts = path.split('/').skip(4);
        let id = parts.next().and_then(|p| p.parse::<u64>().ok());
        let side = match parts.next() {
            None => SMALL_SIDE,
            Some("large") => PREVIEW_SIDE,
            Some(_) => return Err(missing()),
        };
        // only the waiting pages, no others the core holds
        let id = id
            .filter(|id| {
                let ours = |d: &draft::Draft| d.leaves.iter().any(|l| l.id == *id);
                self.drafts.with(ours).unwrap_or(false)
            })
            .ok_or_else(missing)?;
        let jpeg = self.core().page_jpeg(id).ok_or_else(missing)?;
        // a page in full takes some 100 MB for a moment: not all of them at once
        let _turn = self.decoding.acquire().await.map_err(broken)?;
        let small = tokio::task::spawn_blocking(move || {
            let img = lectoscan_doc::page::decode(&jpeg).ok()?;
            lectoscan_doc::page::encode_rgb(&pdf_view::shrink(img, side), 82).ok()
        });
        let small = small.await.map_err(broken)?.ok_or_else(missing)?;
        Ok(reply(StatusCode::OK, small, "image/jpeg"))
    }

    /// Saves the waiting scan in its own task, which holds `work`; `false` without one (or when it
    /// is no longer as `seen`). Pages that cannot be saved anywhere wait on.
    fn save_draft(&self, name: Option<String>, seen: Option<u64>, work: Work) -> bool {
        let Some(d) = self.drafts.take(seen) else {
            return false;
        };
        let order = d.order();
        let mut result = d.result;
        // looked at: a message of one of its scans is no longer news
        result.error = None;
        {
            let mut live = lock(&self.live);
            live.begin();
            live.saving = true;
        }
        let (hub, drafts, live) = (self.hub.clone(), self.drafts.clone(), self.live.clone());
        tokio::spawn(async move {
            let _work = work;
            // every page left out: saved as scanned rather than lost (the page itself asks)
            let order = (!order.is_empty()).then_some(order);
            let left = |r| drafts.put_back(r);
            hub.save_pages(result, order, name.as_deref(), Source::Web, Some(&left))
                .await;
            lock(&live).saving = false;
        });
        true
    }

    /// Saves the waiting scan when nobody looks at it any more.
    fn save_forgotten(&self) {
        if self.drafts.due(self.cfg.review_wait)
            && let Ok(work) = self.work.clone().try_lock_owned()
            && self.save_draft(None, None, work)
        {
            self.core()
                .log()
                .info("web interface: no browser looks at the waiting scan any more, saving it");
        }
    }

    /// `/api/documents/<id>/page/<n>` (from 1) and `/api/documents/<id>/file/<n>`.
    async fn document(&self, path: &str) -> Reply {
        let mut parts = path.split('/').skip(3);
        let id = parts.next().and_then(|p| p.parse::<u64>().ok());
        let what = parts.next().unwrap_or_default().to_owned();
        let n = parts.next().and_then(|p| p.parse::<usize>().ok());
        let (Some(id), Some(n)) = (id, n.and_then(|n| n.checked_sub(1))) else {
            return Err(missing());
        };
        // only files of the list, never a path from the browser
        let e = self.core().recent_entry(id).ok_or_else(missing)?;
        match what.as_str() {
            "page" => {
                let jpeg = tokio::task::spawn_blocking(move || preview(&e, n)).await;
                let jpeg = jpeg
                    .map_err(broken)?
                    .ok_or((StatusCode::NOT_FOUND, t("web.no_preview")))?;
                Ok(reply(StatusCode::OK, jpeg, "image/jpeg"))
            }
            "file" => {
                let file = e.files.get(n).ok_or_else(missing)?;
                let data = tokio::fs::read(file).await.map_err(|_| missing())?;
                let name = file.file_name().unwrap_or_default().to_string_lossy();
                download(file, &name, data)
            }
            _ => Err(missing()),
        }
    }

    /// `/api/documents/zip/<id>,<id>`: the files of these documents in one ZIP. With `/check`
    /// behind only whether there is one: a browser does not show why a download failed.
    async fn zip(&self, path: &str) -> Reply {
        let (ids, check) = match path.strip_suffix("/check") {
            Some(ids) => (ids, true),
            None => (path, false),
        };
        let mut files = Vec::new();
        for id in ids.split(',') {
            let id = id.parse().map_err(|_| missing())?;
            // only files of the list, never a path from the browser
            files.extend(self.core().recent_entry(id).ok_or_else(missing)?.files);
        }
        let plan = tokio::task::spawn_blocking(move || zip::plan(files))
            .await
            .map_err(broken)?
            .map_err(|e| match e {
                zip::Fault::Missing => missing(),
                zip::Fault::TooBig => refused(t("web.zip_big")),
            })?;
        if check {
            return json(&json!({ "size": plan.size }));
        }
        let mut r = reply(StatusCode::OK, Bytes::new(), "application/zip");
        r.headers_mut()
            .insert(header::CONTENT_LENGTH, HeaderValue::from(plan.size));
        r.headers_mut().insert(
            header::CONTENT_DISPOSITION,
            HeaderValue::from_static("attachment; filename=\"Lectoscan.zip\""),
        );
        *r.body_mut() = zip::send(plan).boxed();
        Ok(r)
    }

    fn profiles(&self) -> Reply {
        let s = self.core().settings();
        let root = &self.cfg.scans;
        let list: Vec<_> = s
            .profiles
            .iter()
            .map(|p| {
                let core = self.core();
                let has = profile::Has {
                    paperless: core.has_paperless_token(&p.id).unwrap_or(false),
                    webdav: core.has_webdav_password(&p.id).unwrap_or(false),
                    s3: core.has_s3_secret(&p.id).unwrap_or(false),
                };
                profile::view(p, root, p.id == s.profile, has)
            })
            .collect();
        json(&json!({
            "profiles": list,
            "scans": root.display().to_string(),
            "on_panel": s.panel_profiles,
            // else the Scan button takes the active profile, whatever is chosen on the scanner
            "panel_chooses": s.panel_profiles && self.core().model().is_none_or(|m| m.panel_choice),
        }))
    }

    /// A stored token or password goes only to the server it was typed for: whoever sits at the
    /// browser could else send it to one of their own.
    /// Counts for every place that keeps its secret, also one a JPEG profile sends nothing to, and
    /// for the one `asked` to be tried.
    fn same_servers(
        &self,
        old: Option<&Profile>,
        new: &Profile,
        s: &profile::Secrets,
        asked: Option<Place>,
    ) -> Result<(), (StatusCode, String)> {
        let Some(old) = old else { return Ok(()) };
        let core = self.core();
        let moved = |on: bool, typed: &str, a: &str, b: &str, has: Result<bool, String>| {
            on && typed.trim().is_empty()
                && a.trim() != b.trim()
                && has.unwrap_or(true)
                && !profile::same_server(a, b)
        };
        let paperless = moved(
            keeps_token(new) || asked == Some(Place::Paperless),
            &s.paperless_token,
            &old.paperless_url,
            &new.paperless_url,
            core.has_paperless_token(&old.id),
        );
        let webdav = moved(
            new.sends_to_webdav() || asked == Some(Place::Webdav),
            &s.webdav_password,
            &old.webdav_url,
            &new.webdav_url,
            core.has_webdav_password(&old.id),
        );
        if paperless || webdav {
            return Err(refused(t("web.secret_again")));
        }
        Ok(())
    }

    /// Tries the place `f.what` with the values in the form.
    async fn check(&self, f: &CheckForm) -> Reply {
        let core = self.core();
        let s = core.settings();
        let old = s.profiles.iter().find(|p| p.id == f.profile.id);
        let p = profile::apply(&f.profile, old, &self.cfg.scans).map_err(refused)?;
        self.same_servers(old, &p, &f.secrets, Some(f.what))?;
        let id = old.map_or("", |p| p.id.as_str());
        let text = match f.what {
            Place::Paperless => {
                core.check_paperless(&p.paperless_url, Some(&f.secrets.paperless_token), id)
                    .await
            }
            Place::Webdav => {
                let pw = Some(f.secrets.webdav_password.as_str());
                core.check_webdav(&p.webdav_url, &p.webdav_user, &p.webdav_folder, pw, id)
                    .await
            }
            Place::S3 => {
                core.check_s3(&p.s3, Some(f.secrets.s3_secret.trim()), id)
                    .await
            }
        };
        json(&json!({ "text": text.map_err(refused)? }))
    }

    fn save_profile(&self, form: &ProfileForm) -> Reply {
        let (f, typed) = (&form.profile, &form.secrets);
        let core = self.core();
        let s = core.settings();
        let old = s.profiles.iter().find(|p| p.id == f.id);
        if old.is_none() && !f.id.is_empty() {
            return Err((StatusCode::NOT_FOUND, t("profiles.gone")));
        }
        let p = profile::apply(f, old, &self.cfg.scans).map_err(refused)?;
        self.same_servers(old, &p, typed, None)?;
        let secrets = [
            (typed.paperless_token.trim(), keeps_token(&p)),
            (typed.webdav_password.as_str(), p.sends_to_webdav()),
            (typed.s3_secret.trim(), p.sends_to_s3()),
        ];
        for (v, _) in secrets.iter().filter(|(v, _)| !v.is_empty()) {
            core.log().protect(Secret::Id, v);
        }
        let new = NewSecrets {
            token: Some(secrets[0].0),
            webdav_password: Some(secrets[1].0),
            s3_secret: Some(secrets[2].0),
            ..NewSecrets::default()
        };
        let keep: Vec<(&str, Option<&str>)> = SECRET_NAMES
            .into_iter()
            .zip(secrets)
            .filter(|(_, (v, on))| !v.is_empty() || !on)
            .map(|(key, (v, on))| (key, on.then_some(v)))
            .collect();
        if keep.iter().any(|(_, v)| v.is_some()) {
            // a profile without its secret would keep the next start from working
            config::try_secrets(&self.cfg.secrets).map_err(refused)?;
        }
        if let Some(o) = old {
            // its token and passwords may be kept under its (old) name
            self.keep_secrets(&s, o).map_err(refused)?;
        }
        let now = core.save_profile_all(p, &new).map_err(refused)?;
        // the store is in memory: for the next start they go into the secrets file
        let id = match old {
            Some(o) => Some(o.id.clone()),
            None => now.profiles.last().map(|p| p.id.clone()),
        };
        if let Some(id) = id {
            config::store_profile_secrets(&self.cfg.secrets, &id, &keep).map_err(refused)?;
        }
        self.profiles()
    }

    /// See [`config::keep_profile_secrets`]: for `p`, one of the profiles of `s`.
    fn keep_secrets(&self, s: &Settings, p: &Profile) -> Result<(), String> {
        let shared = s.profiles.iter().any(|q| q.id != p.id && q.name == p.name);
        config::keep_profile_secrets(&self.cfg.secrets, &p.name, &p.id, shared)
    }

    fn settings(&self) -> Reply {
        let core = self.core();
        let s = core.settings();
        json(&json!({
            "ip": core.scanner_ip().map(|ip| ip.to_string()).unwrap_or_default(),
            "ip_fixed": self.cfg.ip_fixed,
            "use_scanner": s.use_scanner,
            "usb": core.usb_names(),
            "language": s.language.resolve().code(),
            "switches": self.host.switches(),
            "model": core.model().map(|m| m.name),
            "paired": core.has_identity(),
            "other": s.sane.as_ref().map(|c| c.label.clone()),
            "version": env!("CARGO_PKG_VERSION"),
        }))
    }

    fn push(&self) -> Reply {
        let core = self.core();
        json(&json!({
            "push": core.settings().push,
            "has_token": push::has_token(&core),
        }))
    }

    async fn save_settings(&self, f: SettingsForm) -> Reply {
        let core = self.core();
        let ip = f.ip.trim();
        let address = match ip {
            "" => None,
            ip => Some(
                ip.parse::<Ipv4Addr>()
                    .map_err(|_| refused(t("web.address_invalid")))?,
            ),
        };
        if !self.cfg.ip_fixed && address != core.scanner_ip() {
            if core.is_scanning() {
                return Err((StatusCode::CONFLICT, t("error.scan_running")));
            }
            core.set_address(address).map_err(refused)?;
            // the service's loop connects to the new address
            core.shutdown().await;
        }
        if !self.cfg.ip_fixed && f.use_scanner != core.settings().use_scanner {
            core.choose_scanner(&f.use_scanner, None)
                .await
                .map_err(refused)?;
        }
        let lang = match f.language {
            Lang2::De => Lang::De,
            Lang2::En => Lang::En,
            Lang2::Fr => Lang::Fr,
            Lang2::Es => Lang::Es,
            Lang2::It => Lang::It,
        };
        let mut s = core.settings();
        if s.language != language(lang) {
            s.language = language(lang);
            core.set_settings(s).map_err(refused)?;
            i18n::set_language(lang);
        }
        self.host.switch(&f.ocr, f.airscan).await.map_err(refused)?;
        self.settings()
    }

    /// What pairing will need: which kind of scanner answers, and where.
    async fn pair_info(&self) -> Reply {
        let core = self.core();
        let found = core.search().await;
        let kind = core.setup_kind().await;
        json(&json!({
            "found": found.first().map(ToString::to_string),
            "model": core.model().map(|m| m.name),
            "kind": kind,
            "confirm": kind == "panel" && core.pairing_needs_panel().await,
            "paired": core.has_identity(),
        }))
    }

    async fn pair(&self, f: PairForm) -> Reply {
        let Ok(busy) = self.pairing.clone().try_lock_owned() else {
            return Err((StatusCode::CONFLICT, t("setup.pairing")));
        };
        let core = self.core().clone();
        if !f.password.is_empty() {
            core.log()
                .protect(lectoscan_app::diag::Secret::Id, &f.password);
            core.set_scanner_password(&f.password).map_err(refused)?;
            config::store_scanner_password(&self.cfg.secrets, &f.password).map_err(refused)?;
        }
        // its own task: a write to the scanner's user list must never be cut short
        let job = tokio::spawn(async move {
            let _busy = busy;
            core.pair().await
        });
        let done = job.await.map_err(broken)?.map_err(refused)?;
        json(&json!({ "ready": done.profile_written }))
    }
}

/// How the secrets file calls the secrets typed with a profile.
const SECRET_NAMES: [&str; 3] = ["paperless_token", "webdav_password", "s3_secret"];

/// Whether `p` keeps a Paperless-ngx token: a JPEG profile too, which sends nothing there but
/// does when it is a PDF one again (as the core decides it).
fn keeps_token(p: &Profile) -> bool {
    p.destination != Destination::Folder
}

fn language(l: Lang) -> Language {
    match l {
        Lang::De => Language::De,
        Lang::En => Language::En,
        Lang::Fr => Language::Fr,
        Lang::Es => Language::Es,
        Lang::It => Language::It,
    }
}

/// Follows the hub's events until the hub goes.
async fn follow(mut events: broadcast::Receiver<Event>, live: Arc<Mutex<Live>>) {
    loop {
        match events.recv().await {
            Ok(e) => lock(&live).take(e),
            Err(broadcast::error::RecvError::Lagged(_)) => {}
            Err(broadcast::error::RecvError::Closed) => return,
        }
    }
}

async fn serve(listener: TcpListener, site: Arc<Site>, mut stop: watch::Receiver<bool>) {
    let mut conns = JoinSet::new();
    let follower = tokio::spawn(follow(site.hub.subscribe(), site.live.clone()));
    let mut refused_logged = false;
    let mut look =
        tokio::time::interval((site.cfg.review_wait / 20).max(Duration::from_millis(50)));
    loop {
        tokio::select! {
            _ = look.tick() => site.save_forgotten(),
            _ = stop.wait_for(|s| *s) => break,
            Some(_) = conns.join_next(), if !conns.is_empty() => {}
            accepted = listener.accept(), if conns.len() < MAX_CONNECTIONS => {
                let Ok((stream, peer)) = accepted else {
                    continue;
                };
                if !site.cfg.any_source && !is_local(peer.ip()) {
                    // the address itself stays out of the log
                    if !refused_logged {
                        site.core().log().warn(
                            "web interface: refused a connection from outside the local network",
                        );
                        refused_logged = true;
                    }
                    continue;
                }
                let site = site.clone();
                conns.spawn(async move {
                    let svc = hyper::service::service_fn(move |req| {
                        let site = site.clone();
                        async move { Ok::<_, Infallible>(site.handle(req, peer.ip()).await) }
                    });
                    let _ = hyper::server::conn::http1::Builder::new()
                        .timer(TokioTimer::new())
                        .header_read_timeout(CLIENT_WAIT)
                        .serve_connection(TokioIo::new(stream), svc)
                        .await;
                });
            }
        }
    }
    follower.abort();
    conns.shutdown().await;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(list: &[(&'static str, &'static str)]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for (k, v) in list {
            h.append(HeaderName::from_static(k), HeaderValue::from_static(v));
        }
        h
    }

    #[test]
    fn only_this_page_may_change_something() {
        let ok = |l: &[(&'static str, &'static str)]| from_this_page(&headers(l));
        let host = ("host", "192.0.2.5:8766");
        assert!(ok(&[host, ("origin", "http://192.0.2.5:8766")]));
        // another service on the same machine, another site, a page without an origin
        assert!(!ok(&[host, ("origin", "http://192.0.2.5:8080")]));
        assert!(!ok(&[host, ("origin", "http://site.example")]));
        assert!(!ok(&[host, ("origin", "null")]));
        assert!(!ok(&[host, ("sec-fetch-site", "same-site")]));
        // behind a proxy with HTTPS that names another host
        assert!(ok(&[
            ("host", "127.0.0.1:8766"),
            ("origin", "https://scan.example"),
            ("sec-fetch-site", "same-origin")
        ]));
        // no browser
        assert!(ok(&[host]));
    }

    #[test]
    fn the_session_is_found_among_other_cookies() {
        let h = headers(&[("cookie", "a=1; lectoscan_web=abc; b=2")]);
        assert_eq!(session(&h), Some("abc"));
        assert_eq!(session(&headers(&[("cookie", "xlectoscan_web=abc")])), None);
        assert_eq!(session(&HeaderMap::new()), None);
    }

    #[test]
    fn file_names_are_encoded() {
        assert_eq!(
            attachment("Bäcker \"1\"\r\n.pdf"),
            "attachment; filename*=UTF-8''B%C3%A4cker%20%221%22%0D%0A.pdf"
        );
    }

    #[test]
    fn the_page_gets_the_texts_it_uses() {
        for lang in Lang::ALL {
            let s = strings(lang);
            assert_eq!(s["web.scan"], i18n::text(lang, "web.scan"));
            assert!(s.contains_key("web.scan") && s.contains_key("profiles.title"));
            // not every text of the app
            assert!(s.len() < 260, "{}", s.len());
        }
    }
}
