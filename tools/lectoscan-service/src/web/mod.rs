//! The web interface: a small page to pair, scan, look at the recent scans, and change profiles
//! and settings from a browser on the local network. Its own server and its own password; the
//! API for scripts ([`lectoscan_automation::api`]) stays closed to browsers.
//!
//! What keeps others out: only addresses of the local network are answered, everything but the
//! page itself needs a signed-in browser (see [`auth`]), and a request that changes something
//! must come from this page (its `Origin` is this host). It speaks plain HTTP: over the internet
//! only through a VPN or a proxy with HTTPS.

pub mod auth;
pub mod profile;

use std::convert::Infallible;
use std::future::Future;
use std::net::{IpAddr, Ipv4Addr};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use http_body_util::{BodyExt, Full, Limited};
use hyper::body::{Bytes, Incoming};
use hyper::header::{self, HeaderMap, HeaderName, HeaderValue};
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::{TokioIo, TokioTimer};
use lectoscan_app::core::{Connection, Core};
use lectoscan_app::history::Entry;
use lectoscan_app::i18n::{self, Lang, t};
use lectoscan_app::settings::Language;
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

/// The port unless another is set.
pub const DEFAULT_PORT: u16 = 8766;

const MAX_BODY: usize = 64 * 1024;
const CLIENT_WAIT: Duration = Duration::from_secs(20);
const MAX_CONNECTIONS: usize = 64;
/// The longest side of a page in the preview.
const PREVIEW_SIDE: u32 = 1600;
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

    /// Stops serving. A scan it started is still saved, a pairing finished.
    pub async fn stop(self) {
        let _ = self.stop.send(true);
        let _ = self.task.await;
        let _ = self.site.pairing.lock().await;
    }
}

/// The scan running now and how the last one ended.
#[derive(Debug, Clone, Default, Serialize)]
struct Live {
    /// The scanner feeds or the pages are prepared.
    running: bool,
    done: usize,
    total: usize,
    /// Counts the scans ended, so the page notices the next one.
    ended: u64,
    error: Option<String>,
    saved: Vec<String>,
}

impl Live {
    fn take(&mut self, e: Event) {
        match e {
            Event::ScanStarted { .. } => {
                *self = Live {
                    running: true,
                    ended: self.ended,
                    ..Live::default()
                }
            }
            Event::Page { done, total } => (self.done, self.total) = (done, total),
            Event::Saved(d) => self.saved.push(d.name),
            Event::ScanFailed { message, .. } => self.error = Some(message),
            Event::ScanFinished { .. } => {
                self.running = false;
                self.ended += 1;
            }
        }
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
}

type Body = Full<Bytes>;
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
    let mut r = Response::new(Full::new(body.into()));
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
    static DE: OnceLock<Map<String, Value>> = OnceLock::new();
    static EN: OnceLock<Map<String, Value>> = OnceLock::new();
    let cell = match lang {
        Lang::De => &DE,
        Lang::En => &EN,
    };
    cell.get_or_init(|| {
        let mut all = i18n::strings(lang);
        all.retain(|k, _| {
            SCRIPT.contains(&format!("'{k}'")) || INDEX.contains(&format!("=\"{k}\""))
        });
        all
    })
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
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct PairForm {
    #[serde(default)]
    password: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SettingsForm {
    ip: String,
    language: Lang2,
    ocr: String,
    airscan: bool,
}

#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "lowercase")]
enum Lang2 {
    De,
    En,
}

/// Reads a JSON body.
async fn body<T: DeserializeOwned>(req: Request<Incoming>) -> Result<T, (StatusCode, String)> {
    let read = Limited::new(req.into_body(), MAX_BODY).collect();
    let bytes = match tokio::time::timeout(CLIENT_WAIT, read).await {
        Ok(Ok(b)) => b.to_bytes(),
        Ok(Err(_)) => return Err((StatusCode::PAYLOAD_TOO_LARGE, "too large".into())),
        Err(_) => return Err((StatusCode::REQUEST_TIMEOUT, "too slow".into())),
    };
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
                self.scan(&f.profile)
            }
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
            ("GET", p) if p.starts_with("/api/documents/") => self.document(p).await,
            ("GET", "/api/profiles") => self.profiles(),
            ("POST", "/api/profiles") => {
                let f: profile::Form = body(req).await?;
                self.save_profile(&f)
            }
            ("DELETE", p) if p.starts_with("/api/profiles/") => {
                let id = &p["/api/profiles/".len()..];
                core.delete_profile(id).map_err(refused)?;
                self.profiles()
            }
            ("GET", "/api/settings") => self.settings(),
            ("POST", "/api/settings") => {
                let f: SettingsForm = body(req).await?;
                self.save_settings(f).await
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
            _ => Err((StatusCode::NOT_FOUND, "not found".into())),
        }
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

    fn state(&self) -> Value {
        let core = self.core();
        let status = self.hub.status();
        let mut live = lock(&self.live).clone();
        // a phone scanning over AirScan is no scan of the hub
        live.running |= status.scanning;
        json!({
            "connection": status.connection,
            "connected": status.connected,
            "text": core.last_connection().map(|c| core.connection_text(&c)),
            "model": core.model().map(|m| m.name),
            "paper": status.paper,
            "paired": core.has_identity(),
            "last": status.last_scan.map(|d| d.id),
            "live": live,
        })
    }

    fn scan(&self, id: &str) -> Reply {
        let core = self.core();
        if core.is_scanning() {
            return Err((StatusCode::CONFLICT, t("error.scan_running")));
        }
        if !core.settings().profiles.iter().any(|p| p.id == id) {
            return Err((StatusCode::NOT_FOUND, t("profiles.gone")));
        }
        core.log().info("web interface: scan asked for");
        // its own task: closing the browser does not cut the scan or its saving short
        let (hub, id) = (self.hub.clone(), id.to_owned());
        tokio::spawn(async move { hub.scan(Job::Profile(id), Source::Web).await });
        json(&json!({}))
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
                let kind = if is_pdf(file) {
                    "application/pdf"
                } else {
                    "image/jpeg"
                };
                let mut r = reply(StatusCode::OK, data, kind);
                let name = file.file_name().unwrap_or_default().to_string_lossy();
                r.headers_mut().insert(
                    header::CONTENT_DISPOSITION,
                    HeaderValue::from_str(&attachment(&name)).map_err(broken)?,
                );
                Ok(r)
            }
            _ => Err(missing()),
        }
    }

    fn profiles(&self) -> Reply {
        let s = self.core().settings();
        let root = &self.cfg.scans;
        let list: Vec<_> = s
            .profiles
            .iter()
            .map(|p| profile::view(p, root, p.id == s.profile))
            .collect();
        json(&json!({
            "profiles": list,
            "scans": root.display().to_string(),
            "on_panel": s.panel_profiles,
        }))
    }

    fn save_profile(&self, f: &profile::Form) -> Reply {
        let core = self.core();
        let s = core.settings();
        let old = s.profiles.iter().find(|p| p.id == f.id);
        if old.is_none() && !f.id.is_empty() {
            return Err((StatusCode::NOT_FOUND, t("profiles.gone")));
        }
        let p = profile::apply(f, old, &self.cfg.scans).map_err(refused)?;
        if let Some(o) = old
            && o.name != p.name
        {
            // its token and passwords may be kept under its name
            config::keep_profile_secrets(&self.cfg.secrets, &o.name, &o.id).map_err(refused)?;
        }
        core.save_profile(p).map_err(refused)?;
        self.profiles()
    }

    fn settings(&self) -> Reply {
        let core = self.core();
        let s = core.settings();
        json(&json!({
            "ip": core.scanner_ip().map(|ip| ip.to_string()).unwrap_or_default(),
            "ip_fixed": self.cfg.ip_fixed,
            "language": s.language.resolve().code(),
            "switches": self.host.switches(),
            "model": core.model().map(|m| m.name),
            "paired": core.has_identity(),
            "version": env!("CARGO_PKG_VERSION"),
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
            match address {
                Some(ip) => core.set_scanner_ip(ip).map_err(refused)?,
                None => core.clear_scanner_ip(),
            }
            // the service's loop connects to the new address
            core.shutdown().await;
        }
        let lang = match f.language {
            Lang2::De => Lang::De,
            Lang2::En => Lang::En,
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

fn language(l: Lang) -> Language {
    match l {
        Lang::De => Language::De,
        Lang::En => Language::En,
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
    loop {
        tokio::select! {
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
        for lang in [Lang::De, Lang::En] {
            let s = strings(lang);
            assert!(s.contains_key("web.scan") && s.contains_key("profiles.title"));
            assert!(s.len() < 150, "{}", s.len());
        }
    }
}
