//! The app's state: one scanner session, the scanned pages, settings and identity.
//!
//! Everything returns plain values or German messages, so the window layer only passes them on.

use std::collections::BTreeMap;
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use onyxscan_doc::{PdfPage, TextLine, write_pdf};
use onyxscan_net::{Endpoint, Error, Identity, Page, ScanSettings, Session, Trigger};
use onyxscan_proto::scsi::Side;
use serde::Serialize;

use crate::backup::{self, BackupFile, BackupInfo, IdentityPlan, ImportOutcome, ScannerEntry};
use crate::files::{file_name, write_unique};
use crate::settings::Settings;

/// Where the app keeps its files (`settings.json`, `identity.json`, `scanner.json`, `backups/`).
#[derive(Debug, Clone)]
pub struct AppDirs {
    /// The app folder (see [`AppDirs::standard`]).
    pub base: PathBuf,
}

impl AppDirs {
    /// Windows: `%APPDATA%\Onyxscan`; Linux: `~/.config/onyxscan` (or `$XDG_CONFIG_HOME`).
    pub fn standard() -> AppDirs {
        #[cfg(windows)]
        let base = std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .or_else(dirs::config_dir)
            .unwrap_or_else(|| PathBuf::from("."))
            .join("Onyxscan");
        #[cfg(not(windows))]
        let base = dirs::config_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("onyxscan");
        AppDirs { base }
    }

    fn identity(&self) -> PathBuf {
        self.base.join("identity.json")
    }

    fn scanner(&self) -> PathBuf {
        self.base.join("scanner.json")
    }
}

/// Result of trying to reach the scanner.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", content = "message", rename_all = "snake_case")]
pub enum Connection {
    /// A session is open.
    Connected,
    /// A session is open, but Onyxscan is selected on the panel and has no profile there: the
    /// panel answers Scan with "Das Gerät antwortet nicht". Pairing again writes the profile.
    ProfileMissing,
    /// No identity yet: the setup has to pair first.
    NotPaired,
    /// Onyxscan is not the user selected on the panel.
    NotSelected,
    /// Another program (ScanSnap Home) holds the scanner.
    Busy,
    /// No scanner found or it does not answer.
    NotFound,
    /// Anything else, with the message.
    Failed(String),
}

/// A scanned page as the window sees it; the image is fetched with [`Core::page_jpeg`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PageInfo {
    /// Stable id for ordering, saving and discarding.
    pub id: u64,
    /// Sheet number, from 1.
    pub sheet: u32,
    /// `front` or `back`.
    pub side: &'static str,
    /// Pixels.
    pub width: u32,
    /// Pixels.
    pub height: u32,
    /// Suggested clockwise turn (0, 90, 180, 270) that makes the page readable.
    pub rotate: u16,
    /// Nothing on the page but paper (an empty back side); left out of the PDF when the
    /// settings say so, see [`save_order`].
    pub blank: bool,
}

/// The pages to save in this order with their turns: blank pages are left out with
/// `drop_blank`, unless every page is blank (then the scan had a reason).
pub fn save_order(pages: &[PageInfo], drop_blank: bool) -> Vec<(u64, u16)> {
    let keep_all = !drop_blank || pages.iter().all(|p| p.blank);
    pages
        .iter()
        .filter(|p| keep_all || !p.blank)
        .map(|p| (p.id, p.rotate))
        .collect()
}

/// What a scan brought: the pages that arrived and, if it stopped early, why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ScanResult {
    /// Pages in scanner order (front, back, next sheet, …).
    pub pages: Vec<PageInfo>,
    /// Error message if the scan failed or stopped (pages may still be there).
    pub error: Option<String>,
}

/// Result of pairing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PairOutcome {
    /// The Onyxscan profile was written (only once Onyxscan is selected on the panel).
    pub profile_written: bool,
}

#[derive(Clone)]
struct StoredPage {
    /// Shared, so saving can work on the pages without holding the lock.
    jpeg: Arc<[u8]>,
    width: u32,
    height: u32,
    dpi: u16,
}

/// Resets the scan flag when a scan ends, also when its future is dropped.
struct ScanFlag<'a>(&'a AtomicBool);

impl Drop for ScanFlag<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

/// The app's state. Share it as `Arc<Core>`.
pub struct Core {
    dirs: AppDirs,
    /// Fixed address and ports (tests, or a scanner set by hand); `None` means search.
    fixed: Option<Endpoint>,
    settings: Mutex<Settings>,
    session: tokio::sync::Mutex<Option<Session>>,
    scanning: AtomicBool,
    /// Set when the session opened: Onyxscan is selected on the panel but has no profile.
    profile_missing: AtomicBool,
    pages: Mutex<BTreeMap<u64, StoredPage>>,
    next_id: AtomicU64,
    /// When the network was last searched for a scanner that moved to another address.
    last_search: Mutex<Option<Instant>>,
}

/// How many recently used folders are offered.
const RECENT_FOLDERS: usize = 5;
const CLOSE_LIMIT: Duration = Duration::from_secs(15);
const SEARCH_WAIT: Duration = Duration::from_secs(2);
/// Quick look whether the remembered address answers (a scanner in the LAN answers in ms).
const PROBE_WAIT: Duration = Duration::from_millis(1500);
/// A scanner that does not answer at its remembered address is mostly asleep, not moved: look
/// for a new address only this often.
const SEARCH_EVERY: Duration = Duration::from_secs(30);

/// Whether it is time to search the network again (see [`SEARCH_EVERY`]).
fn search_due(last: Option<Instant>, now: Instant) -> bool {
    last.is_none_or(|t| now.saturating_duration_since(t) >= SEARCH_EVERY)
}

fn connection_of(e: &Error) -> Connection {
    match e {
        Error::NotSelected => Connection::NotSelected,
        Error::Busy => Connection::Busy,
        Error::Unreachable(_) | Error::Timeout(_) => Connection::NotFound,
        other => Connection::Failed(other.to_string()),
    }
}

fn now_local() -> time::OffsetDateTime {
    time::OffsetDateTime::now_local().unwrap_or_else(|_| time::OffsetDateTime::now_utc())
}

impl Core {
    /// A core that searches the scanner on the network.
    pub fn new(dirs: AppDirs) -> Core {
        Core::build(dirs, None)
    }

    /// A core that always talks to `ep` (tests, fake scanner).
    pub fn with_endpoint(dirs: AppDirs, ep: Endpoint) -> Core {
        Core::build(dirs, Some(ep))
    }

    fn build(dirs: AppDirs, fixed: Option<Endpoint>) -> Core {
        let settings = Settings::load(&dirs.base);
        Core {
            dirs,
            fixed,
            settings: Mutex::new(settings),
            session: tokio::sync::Mutex::new(None),
            scanning: AtomicBool::new(false),
            profile_missing: AtomicBool::new(false),
            pages: Mutex::new(BTreeMap::new()),
            next_id: AtomicU64::new(1),
            last_search: Mutex::new(None),
        }
    }

    /// The current settings.
    /// Copies the app's files aside before an update replaces `version` (see
    /// [`crate::update_backup`]). Returns the folder.
    pub fn backup_before_update(&self, version: &str) -> Result<PathBuf, String> {
        let t = now_local();
        let stamp = format!(
            "{:04}{:02}{:02}-{:02}{:02}{:02}",
            t.year(),
            u8::from(t.month()),
            t.day(),
            t.hour(),
            t.minute(),
            t.second()
        );
        crate::update_backup::save(&self.dirs.base, version, &stamp)
            .map_err(|e| format!("Sicherung vor dem Update fehlgeschlagen: {e}"))
    }

    /// Notes that an update replaces `version` now (read by the new version's first start).
    pub fn mark_update(&self, version: &str) -> Result<(), String> {
        crate::update_backup::write_marker(&self.dirs.base, version)
            .map_err(|e| format!("Update nicht vorbereitet: {e}"))
    }

    /// The version an update just replaced, once; `None` on an ordinary start (or to withdraw
    /// the note when installing failed).
    pub fn take_update_marker(&self) -> Option<String> {
        crate::update_backup::take_marker(&self.dirs.base)
    }

    pub fn settings(&self) -> Settings {
        self.settings
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    /// Checks and stores new settings.
    pub fn set_settings(&self, s: Settings) -> Result<(), String> {
        check_settings(&s)?;
        s.save(&self.dirs.base)
            .map_err(|e| format!("Einstellungen nicht gespeichert: {e}"))?;
        *self.settings.lock().unwrap_or_else(|p| p.into_inner()) = s;
        Ok(())
    }

    /// Whether this PC has an identity (is paired).
    pub fn has_identity(&self) -> bool {
        self.dirs.identity().exists()
    }

    /// The remembered scanner address.
    pub fn scanner_ip(&self) -> Option<Ipv4Addr> {
        if let Some(ep) = &self.fixed {
            return Some(ep.ip);
        }
        self.remembered_ip()
    }

    /// Remembers a scanner address (also when set by hand in the settings).
    pub fn set_scanner_ip(&self, ip: Ipv4Addr) -> Result<(), String> {
        std::fs::create_dir_all(&self.dirs.base).map_err(|e| e.to_string())?;
        std::fs::write(self.dirs.scanner(), format!("{{\"ip\":\"{ip}\"}}\n"))
            .map_err(|e| format!("Adresse nicht gespeichert: {e}"))
    }

    /// Forgets the remembered address: the next connect searches again.
    pub fn clear_scanner_ip(&self) {
        let _ = std::fs::remove_file(self.dirs.scanner());
    }

    fn endpoint(&self, ip: Ipv4Addr) -> Endpoint {
        match &self.fixed {
            Some(ep) => Endpoint { ip, ..*ep },
            None => Endpoint::scanner(ip),
        }
    }

    /// Searches scanners on the local network (about 2 s).
    pub async fn search(&self) -> Vec<Ipv4Addr> {
        let port = self.endpoint(Ipv4Addr::LOCALHOST).discovery_port;
        let targets = onyxscan_net::host::discovery_targets(port);
        onyxscan_net::find_scanners(&targets, SEARCH_WAIT)
            .await
            .into_iter()
            .map(|(ip, _)| ip)
            .collect()
    }

    /// The address to use and whether it came from memory (then a failure may search again).
    async fn resolve(&self) -> Option<(Ipv4Addr, bool)> {
        if let Some(ep) = &self.fixed {
            return Some((ep.ip, false));
        }
        if let Some(ip) = self.scanner_ip() {
            return Some((ip, true));
        }
        self.search().await.first().map(|ip| (*ip, false))
    }

    /// Opens a session into `slot` unless one is open.
    async fn open_into(&self, slot: &mut Option<Session>) -> Connection {
        if slot.is_some() {
            return self.open_state();
        }
        let id = match Identity::load(self.dirs.identity()) {
            Ok(id) => id,
            Err(_) if !self.has_identity() => return Connection::NotPaired,
            Err(e) => return Connection::Failed(e.to_string()),
        };
        let Some((ip, from_memory)) = self.resolve().await else {
            return Connection::NotFound;
        };
        // A sleeping scanner is off the network: find out in a moment instead of waiting for
        // a full open to time out, and search for a new address only now and then.
        if from_memory
            && !onyxscan_net::reachable(ip, self.endpoint(ip).control_port, PROBE_WAIT).await
        {
            let now = Instant::now();
            if !search_due(
                *self.last_search.lock().unwrap_or_else(|p| p.into_inner()),
                now,
            ) {
                return Connection::NotFound;
            }
            *self.last_search.lock().unwrap_or_else(|p| p.into_inner()) = Some(now);
            let Some(new_ip) = self.search().await.into_iter().find(|f| *f != ip) else {
                return Connection::NotFound;
            };
            return match Session::open(self.endpoint(new_ip), id.clone()).await {
                Ok(s) => self.opened(slot, s, new_ip, &id).await,
                Err(e) => connection_of(&e),
            };
        }
        let opened = match Session::open(self.endpoint(ip), id.clone()).await {
            Err(Error::Unreachable(_) | Error::Timeout(_)) if from_memory => {
                // The remembered address may be stale: search once.
                match self.search().await.into_iter().find(|f| *f != ip) {
                    Some(new_ip) => Session::open(self.endpoint(new_ip), id.clone())
                        .await
                        .map(|s| (s, new_ip)),
                    None => return Connection::NotFound,
                }
            }
            other => other.map(|s| (s, ip)),
        };
        match opened {
            Ok((s, ip)) => self.opened(slot, s, ip, &id).await,
            Err(e) => connection_of(&e),
        }
    }

    /// Keeps a freshly opened session and its address, checks the panel profile.
    async fn opened(
        &self,
        slot: &mut Option<Session>,
        s: Session,
        ip: Ipv4Addr,
        id: &Identity,
    ) -> Connection {
        if self.fixed.is_none() {
            let _ = self.set_scanner_ip(ip);
        }
        *slot = Some(s);
        let missing = profile_missing(self.endpoint(ip), id).await;
        self.profile_missing.store(missing, Ordering::SeqCst);
        self.open_state()
    }

    /// State of an open session.
    fn open_state(&self) -> Connection {
        if self.profile_missing.load(Ordering::SeqCst) {
            Connection::ProfileMissing
        } else {
            Connection::Connected
        }
    }

    /// Connects to the scanner if not connected yet.
    pub async fn connect(&self) -> Connection {
        if self.scanning.load(Ordering::SeqCst) {
            return Connection::Connected;
        }
        let mut slot = self.session.lock().await;
        self.open_into(&mut slot).await
    }

    /// One status poll: `Ok(true)` if the panel's Scan button was pressed. Returns `Ok(false)`
    /// while a scan runs or someone else uses the session; an error drops the session so the
    /// next [`connect`](Self::connect) opens a fresh one.
    pub async fn button_pressed(&self) -> Result<bool, String> {
        if self.scanning.load(Ordering::SeqCst) {
            return Ok(false);
        }
        let Ok(mut slot) = self.session.try_lock() else {
            return Ok(false);
        };
        let Some(s) = slot.as_mut() else {
            return Err("nicht verbunden".into());
        };
        match s.status().await {
            Ok(st) => Ok(st.button_requested()),
            Err(e) => {
                *slot = None;
                Err(e.to_string())
            }
        }
    }

    /// Scans everything in the feeder with the current settings. Pages that arrived are kept,
    /// also when the scan stops early. A second scan while one runs is refused.
    pub async fn scan(&self, trigger: Trigger) -> ScanResult {
        if self
            .scanning
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return ScanResult {
                pages: Vec::new(),
                error: Some("Scan läuft bereits".into()),
            };
        }
        let _flag = ScanFlag(&self.scanning);
        let mut slot = self.session.lock().await;
        let state = self.open_into(&mut slot).await;
        let Some(session) = slot.as_mut() else {
            return ScanResult {
                pages: Vec::new(),
                error: Some(connection_message(&state)),
            };
        };
        let s = self.settings();
        // the scanner sends colour either way; grey is made in `prepare`
        let settings = ScanSettings {
            color: s.color,
            dpi: s.dpi,
            duplex: s.duplex,
        };
        let (pages, error) = match session.scan(settings, trigger).await {
            Ok(pages) => (pages, None),
            Err(Error::Partial { pages, cause }) => (pages, Some(cause.to_string())),
            Err(e) => {
                if matches!(e, Error::Unreachable(_) | Error::Timeout(_)) {
                    *slot = None;
                }
                (Vec::new(), Some(e.to_string()))
            }
        };
        drop(slot);
        let pages = prepare(
            pages,
            Prep {
                dpi: settings.dpi,
                crop: s.crop,
                gray: settings.needs_gray_conversion(),
                orient: s.auto_rotate,
            },
        )
        .await;
        ScanResult {
            pages: self.store(pages, settings.dpi),
            error,
        }
    }

    fn store(&self, pages: Vec<(Page, u16, bool)>, dpi: u16) -> Vec<PageInfo> {
        let mut map = self.pages.lock().unwrap_or_else(|p| p.into_inner());
        pages
            .into_iter()
            .map(|(p, rotate, blank)| {
                let id = self.next_id.fetch_add(1, Ordering::SeqCst);
                let info = PageInfo {
                    id,
                    sheet: p.sheet,
                    side: match p.side {
                        Side::Front => "front",
                        Side::Back => "back",
                    },
                    width: p.width,
                    height: p.height,
                    rotate,
                    blank,
                };
                map.insert(
                    id,
                    StoredPage {
                        jpeg: p.jpeg.into(),
                        width: p.width,
                        height: p.height,
                        dpi,
                    },
                );
                info
            })
            .collect()
    }

    /// The JPEG of a page, if it still exists.
    pub fn page_jpeg(&self, id: u64) -> Option<Vec<u8>> {
        let map = self.pages.lock().unwrap_or_else(|p| p.into_inner());
        map.get(&id).map(|p| p.jpeg.to_vec())
    }

    /// Forgets pages (after saving or discarding).
    pub fn discard(&self, ids: &[u64]) {
        let mut map = self.pages.lock().unwrap_or_else(|p| p.into_inner());
        for id in ids {
            map.remove(id);
        }
    }

    /// The file name the next PDF would get (`name` empty → from the pattern).
    pub fn suggested_name(&self) -> String {
        let s = self.settings();
        let t = now_local();
        file_name(
            &s.name_pattern,
            (t.year(), t.month().into(), t.day(), t.hour(), t.minute()),
            &s.folder,
        )
    }

    /// Writes the pages in `order` (id, clockwise rotation) as one PDF into the default folder.
    /// With text recognition switched on, each page gets an invisible text layer (read off the
    /// async threads, as turned for the PDF); pages that cannot be read, or a system without
    /// text recognition, give pages without text. Never overwrites; on failure the pages stay
    /// so saving can be retried.
    pub async fn save_pdf(
        &self,
        order: &[(u64, u16)],
        name: Option<&str>,
    ) -> Result<PathBuf, String> {
        let folder = self.settings().folder;
        self.save_pdf_in(order, name, &folder).await
    }

    /// Like [`save_pdf`](Self::save_pdf) into `folder`; the folder is then remembered among the
    /// last used ones.
    pub async fn save_pdf_in(
        &self,
        order: &[(u64, u16)],
        name: Option<&str>,
        folder: &Path,
    ) -> Result<PathBuf, String> {
        let name = match name.map(str::trim).filter(|n| !n.is_empty()) {
            Some(n) => n.to_owned(),
            None => self.suggested_name(),
        };
        let name = name
            .strip_suffix(".pdf")
            .unwrap_or(&name)
            .replace(['<', '>', ':', '"', '/', '\\', '|', '?', '*'], "_");
        let pages: Vec<(StoredPage, u16)> = {
            let map = self.pages.lock().unwrap_or_else(|p| p.into_inner());
            order
                .iter()
                .map(|(id, rotate)| {
                    map.get(id)
                        .map(|p| (p.clone(), *rotate))
                        .ok_or_else(|| "Seite nicht mehr vorhanden".to_owned())
                })
                .collect::<Result<_, _>>()?
        };
        let ocr = self.settings().ocr;
        let bytes = tokio::task::spawn_blocking(move || build_pdf(&pages, ocr))
            .await
            .map_err(|e| format!("PDF nicht erstellt: {e}"))??;
        let path =
            write_unique(folder, &name, "pdf", &bytes).map_err(|e| save_error(folder, &e))?;
        self.remember_folder(folder);
        Ok(path)
    }

    /// Puts `folder` first in the list of recently used folders (at most five, no duplicates).
    fn remember_folder(&self, folder: &Path) {
        let mut s = self.settings();
        s.recent_folders.retain(|f| f != folder);
        s.recent_folders.insert(0, folder.to_path_buf());
        s.recent_folders.truncate(RECENT_FOLDERS);
        // the PDF is saved already; a failure to store the list is not worth an error
        let _ = self.set_settings(s);
    }

    /// Pairs with the scanner: creates the identity if needed, stores a backup of the scanner's
    /// user list in `backups/`, then adds Onyxscan. The profile is written only once Onyxscan is
    /// selected on the panel; then pair again.
    pub async fn pair(&self) -> Result<PairOutcome, String> {
        if self.scanning.load(Ordering::SeqCst) {
            return Err("Scan läuft bereits".into());
        }
        let mut slot = self.session.lock().await;
        if let Some(s) = slot.take() {
            let _ = tokio::time::timeout(CLOSE_LIMIT, s.close()).await;
        }
        // the next session checks the profiles again
        self.profile_missing.store(false, Ordering::SeqCst);
        let (ip, _) = self
            .resolve()
            .await
            .ok_or_else(|| connection_message(&Connection::NotFound))?;
        let id = if self.has_identity() {
            Identity::load(self.dirs.identity()).map_err(|e| e.to_string())?
        } else {
            let mac =
                onyxscan_net::host::adapter_mac(ip).unwrap_or_else(onyxscan_net::host::random_mac);
            let id = Identity::generate(mac);
            std::fs::create_dir_all(&self.dirs.base).map_err(|e| e.to_string())?;
            id.save_new(self.dirs.identity())
                .map_err(|e| e.to_string())?;
            id
        };
        let backups = self.dirs.base.join("backups");
        let report = onyxscan_net::pair(self.endpoint(ip), &id, |json| {
            let t = now_local();
            let stem = format!(
                "benutzerliste-{:04}-{:02}-{:02}",
                t.year(),
                u8::from(t.month()),
                t.day()
            );
            write_unique(&backups, &stem, "json", json.as_bytes())
                .map(|_| ())
                .map_err(|e| Error::Backup(e.to_string()))
        })
        .await
        .map_err(|e| e.to_string())?;
        if self.fixed.is_none() {
            let _ = self.set_scanner_ip(ip);
        }
        Ok(PairOutcome {
            profile_written: report.profile_written,
        })
    }

    /// The address in `scanner.json` (unlike [`scanner_ip`](Self::scanner_ip) never the fixed one).
    fn remembered_ip(&self) -> Option<Ipv4Addr> {
        let text = std::fs::read_to_string(self.dirs.scanner()).ok()?;
        let v: serde_json::Value = serde_json::from_str(&text).ok()?;
        v.get("ip")?.as_str()?.parse().ok()
    }

    /// Writes a backup (identity if there is one, settings, scanner address) to `to` for moving
    /// to a new PC. Replaces an older file at `to` (the save dialog asked), but never writes into
    /// the app folder.
    pub fn export_backup(&self, to: &Path) -> Result<(), String> {
        let parent = to
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let same_dir = match (parent.canonicalize(), self.dirs.base.canonicalize()) {
            (Ok(a), Ok(b)) => a == b,
            _ => false,
        };
        if same_dir {
            return Err("Die Sicherung gehört nicht in den Onyxscan-Ordner".into());
        }
        let identity = match std::fs::read_to_string(self.dirs.identity()) {
            Ok(text) => Some(
                serde_json::from_str::<serde_json::Value>(&text)
                    .map_err(|_| "Die Kennung dieses PCs ist beschädigt".to_owned())?,
            ),
            Err(_) => None,
        };
        let t = now_local();
        let file = BackupFile {
            format: backup::FORMAT,
            version: backup::VERSION,
            created: format!(
                "{:04}-{:02}-{:02}T{:02}:{:02}",
                t.year(),
                u8::from(t.month()),
                t.day(),
                t.hour(),
                t.minute()
            ),
            app_version: env!("CARGO_PKG_VERSION"),
            identity,
            settings: Some(self.settings()),
            scanner: self.remembered_ip().map(|ip| ScannerEntry { ip }),
        };
        let json = serde_json::to_string_pretty(&file).map_err(|e| e.to_string())?;
        // write next to the target first, so a failure never leaves half a backup
        let mut tmp = to.as_os_str().to_owned();
        tmp.push(".tmp");
        let tmp = PathBuf::from(tmp);
        let written = std::fs::write(&tmp, json + "\n").and_then(|()| std::fs::rename(&tmp, to));
        written.map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            format!("Sicherung nicht geschrieben: {e}")
        })
    }

    fn read_contents(from: &Path) -> Result<backup::Contents, String> {
        let text = std::fs::read_to_string(from)
            .map_err(|e| format!("{} nicht lesbar: {e}", from.display()))?;
        backup::parse(&text)
    }

    fn identity_plan(&self, incoming: Option<&Identity>) -> IdentityPlan {
        match incoming {
            None => IdentityPlan::None,
            Some(_) if !self.has_identity() => IdentityPlan::Take,
            Some(id) => match Identity::load(self.dirs.identity()) {
                Ok(mine) if mine == *id => IdentityPlan::Same,
                _ => IdentityPlan::Kept,
            },
        }
    }

    /// Reads a backup (or a plain identity file) and tells what importing it would do.
    pub fn read_backup(&self, from: &Path) -> Result<BackupInfo, String> {
        let c = Core::read_contents(from)?;
        let settings_differ = c.settings.as_ref().is_some_and(|s| *s != self.settings());
        Ok(BackupInfo {
            kind: c.kind,
            identity: self.identity_plan(c.identity.as_ref()),
            folder_missing: c.settings.as_ref().is_some_and(|s| !s.folder.is_dir()),
            settings: c.settings,
            settings_differ,
            scanner: c.scanner.is_some(),
        })
    }

    /// Imports a backup. The identity is only taken when this PC has none: replacing one would
    /// orphan this PC's pairing with the scanner. The settings are replaced only with
    /// `replace_settings` (the user confirmed); the scanner address too, unless none is
    /// remembered yet. A plain identity file that cannot be taken is an error.
    pub fn import_backup(
        &self,
        from: &Path,
        replace_settings: bool,
    ) -> Result<ImportOutcome, String> {
        let c = Core::read_contents(from)?;
        let plan = self.identity_plan(c.identity.as_ref());
        if c.kind == "kennung" && plan != IdentityPlan::Take {
            return Err("Es gibt schon eine Kennung; sie wird nicht ersetzt".into());
        }
        let settings = c.settings.filter(|_| replace_settings);
        if let Some(s) = &settings {
            check_settings(s)?;
        }
        if let (IdentityPlan::Take, Some(id)) = (plan, &c.identity) {
            std::fs::create_dir_all(&self.dirs.base).map_err(|e| e.to_string())?;
            id.save_new(self.dirs.identity())
                .map_err(|e| e.to_string())?;
        }
        let settings_replaced = settings.is_some();
        if let Some(s) = settings {
            self.set_settings(s)?;
        }
        let scanner = c
            .scanner
            .filter(|_| replace_settings || self.remembered_ip().is_none());
        if let Some(ip) = scanner {
            self.set_scanner_ip(ip)?;
        }
        Ok(ImportOutcome {
            identity: plan,
            settings_replaced,
            scanner_set: scanner.is_some(),
        })
    }

    /// Closes the session (releases an open scan job), at most 15 s.
    pub async fn shutdown(&self) {
        let Ok(mut slot) = tokio::time::timeout(CLOSE_LIMIT, self.session.lock()).await else {
            return;
        };
        if let Some(s) = slot.take() {
            let _ = tokio::time::timeout(CLOSE_LIMIT, s.close()).await;
        }
    }
}

/// Whether Onyxscan is the user selected on the panel and has no profile there. Reads the user
/// list once (read only); if it cannot be read, nothing is reported.
async fn profile_missing(ep: Endpoint, id: &Identity) -> bool {
    let Ok(text) = onyxscan_net::read_users(ep, id).await else {
        return false;
    };
    let Ok(list) = serde_json::from_str::<serde_json::Value>(&text) else {
        return false;
    };
    selected_without_profile(&list, &id.host_id_hex())
}

/// `list` (as 0x0100 returns it) selects `host_hex` and holds no profile for it.
fn selected_without_profile(list: &serde_json::Value, host_hex: &str) -> bool {
    let selected = onyxscan_proto::users::selected_host(list)
        .is_some_and(|h| h.eq_ignore_ascii_case(host_hex));
    let none = list
        .get("profiles")
        .and_then(serde_json::Value::as_array)
        .is_some_and(Vec::is_empty);
    selected && none
}

/// Settings the app can work with (the scanner knows 150, 300 and 600 dpi).
fn check_settings(s: &Settings) -> Result<(), String> {
    if !matches!(s.dpi, 150 | 300 | 600) {
        return Err(format!("Auflösung {} dpi wird nicht unterstützt", s.dpi));
    }
    Ok(())
}

/// A plain message for a failed save into `folder`.
fn save_error(folder: &Path, e: &std::io::Error) -> String {
    use std::io::ErrorKind;
    let f = folder.display();
    match e.kind() {
        ErrorKind::NotFound => format!("Ordner {f} nicht erreichbar (Laufwerk getrennt?)"),
        ErrorKind::PermissionDenied => format!("Keine Schreibrechte im Ordner {f}"),
        // 183 ERROR_ALREADY_EXISTS / 267 ERROR_DIRECTORY: a file is in the way of the folder
        _ if matches!(e.raw_os_error(), Some(183 | 267))
            || e.kind() == ErrorKind::NotADirectory =>
        {
            format!("Ordner {f} ist nicht nutzbar (dort liegt eine Datei mit dem Namen)")
        }
        _ => {
            let text = e.to_string();
            let text = match text.find(" (os error") {
                Some(i) => text[..i].to_owned(),
                None => text,
            };
            format!("Speichern in {f} fehlgeschlagen: {text}")
        }
    }
}

/// The PDF of `pages` (page, clockwise turn); with `ocr` each page's text is read first, several
/// pages side by side.
fn build_pdf(pages: &[(StoredPage, u16)], ocr: bool) -> Result<Vec<u8>, String> {
    let texts: Vec<Vec<TextLine>> = if ocr {
        read_texts(pages)
    } else {
        vec![Vec::new(); pages.len()]
    };
    let pdf_pages: Vec<PdfPage> = pages
        .iter()
        .zip(&texts)
        .map(|((p, rotate), text)| PdfPage {
            jpeg: &p.jpeg,
            width: p.width,
            height: p.height,
            dpi: p.dpi,
            rotate: *rotate,
            text,
        })
        .collect();
    write_pdf(&pdf_pages).map_err(|e| format!("PDF nicht erstellt: {e}"))
}

/// The text of each page as turned for the PDF, one thread per processor core (at most four:
/// each reading holds the decoded page). A page that cannot be read has no text.
fn read_texts(pages: &[(StoredPage, u16)]) -> Vec<Vec<TextLine>> {
    let threads = std::thread::available_parallelism()
        .map_or(1, |n| n.get())
        .clamp(1, 4);
    let mut out = Vec::with_capacity(pages.len());
    for batch in pages.chunks(threads) {
        std::thread::scope(|scope| {
            let jobs: Vec<_> = batch
                .iter()
                .map(|(p, rotate)| scope.spawn(move || onyxscan_doc::read_text(&p.jpeg, *rotate)))
                .collect();
            for job in jobs {
                let text = job.join().ok().and_then(Result::ok).flatten();
                out.push(text.unwrap_or_default());
            }
        });
    }
    out
}

/// What [`prepare`] does with each page.
#[derive(Debug, Clone, Copy)]
struct Prep {
    dpi: u16,
    /// Cut to the paper and straighten.
    crop: bool,
    /// Convert to grey (the scanner always sends colour).
    gray: bool,
    /// Find the turn that makes the page readable.
    orient: bool,
}

/// Cuts each page to its paper, checks whether it is blank, converts it to grey and finds the
/// turn that makes it readable, off the async threads. Returns each page with its turn and the
/// blank flag. Pages that cannot be read stay as they are: no turn, not blank.
async fn prepare(pages: Vec<Page>, opt: Prep) -> Vec<(Page, u16, bool)> {
    let fallback: Vec<(Page, u16, bool)> = pages.iter().cloned().map(|p| (p, 0, false)).collect();
    tokio::task::spawn_blocking(move || {
        pages
            .into_iter()
            .map(|mut p| {
                let done = onyxscan_doc::page::prepare(
                    &p.jpeg,
                    onyxscan_doc::page::Options {
                        dpi: opt.dpi,
                        crop: opt.crop,
                        gray: opt.gray,
                    },
                );
                let blank = match done {
                    Ok(d) => {
                        if let Some(jpeg) = d.jpeg {
                            p.jpeg = jpeg;
                            p.width = d.width;
                            p.height = d.height;
                        }
                        d.blank
                    }
                    Err(_) => false,
                };
                // a blank page has nothing to read
                let turn = if opt.orient && !blank {
                    onyxscan_doc::orient::upright_rotation(&p.jpeg)
                        .ok()
                        .flatten()
                        .unwrap_or(0)
                } else {
                    0
                };
                (p, turn, blank)
            })
            .collect()
    })
    .await
    .unwrap_or(fallback)
}

/// A short German message for a connection state.
pub fn connection_message(c: &Connection) -> String {
    match c {
        Connection::Connected => "Verbunden".into(),
        Connection::ProfileMissing => {
            "Am Scanner fehlt das Profil „Onyxscan“; das Display meldet beim Scannen „Das Gerät antwortet nicht“".into()
        }
        Connection::NotPaired => "Noch nicht eingerichtet".into(),
        Connection::NotSelected => {
            "Am Scanner ist ein anderer Benutzer gewählt: am Display oben auf den Namen tippen und „Onyxscan“ wählen".into()
        }
        Connection::Busy => "Scanner ist belegt (läuft ScanSnap Home?)".into(),
        Connection::NotFound => "Scanner nicht gefunden: eingeschaltet und im WLAN?".into(),
        Connection::Failed(m) => m.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_address_is_searched_for_at_most_every_half_minute() {
        let now = Instant::now();
        assert!(search_due(None, now));
        assert!(!search_due(Some(now - Duration::from_secs(10)), now));
        assert!(search_due(Some(now - SEARCH_EVERY), now));
        assert!(search_due(Some(now - Duration::from_secs(45)), now));
    }

    #[test]
    fn save_errors_are_plain() {
        use std::io::{Error, ErrorKind};
        let f = Path::new(r"Z:\Scans");
        let m = save_error(f, &Error::from(ErrorKind::NotFound));
        assert_eq!(m, r"Ordner Z:\Scans nicht erreichbar (Laufwerk getrennt?)");
        let m = save_error(f, &Error::from(ErrorKind::PermissionDenied));
        assert_eq!(m, r"Keine Schreibrechte im Ordner Z:\Scans");
        let m = save_error(f, &Error::from_raw_os_error(183));
        assert_eq!(
            m,
            r"Ordner Z:\Scans ist nicht nutzbar (dort liegt eine Datei mit dem Namen)"
        );
        let m = save_error(f, &Error::other("Platte voll (os error 112)"));
        assert_eq!(m, r"Speichern in Z:\Scans fehlgeschlagen: Platte voll");
    }

    #[test]
    fn only_our_selected_user_without_profiles_counts_as_missing() {
        let list = |sel: &str, profiles: serde_json::Value| {
            serde_json::json!({"conn_user": {"select": {"id": sel, "kind": 1}, "users": []},
                "profiles": profiles, "version": 3})
        };
        let me = "1122334455667788";
        assert!(selected_without_profile(
            &list(me, serde_json::json!([])),
            me
        ));
        assert!(selected_without_profile(
            &list("AABBCCDDEEFF0011", serde_json::json!([])),
            "aabbccddeeff0011"
        ));
        assert!(!selected_without_profile(
            &list(me, serde_json::json!([{"prof_id": "p"}])),
            me
        ));
        assert!(!selected_without_profile(
            &list("aaaaaaaaaaaaaaaa", serde_json::json!([])),
            me
        ));
        // unusual answers are no reason to alarm
        assert!(!selected_without_profile(&serde_json::json!({}), me));
        assert!(!selected_without_profile(
            &serde_json::json!({"conn_user": {"select": {"id": me}}}),
            me
        ));
    }

    #[test]
    fn scanner_address_is_remembered_and_forgotten() {
        let base = std::env::temp_dir().join(format!("onyxscan-ip-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let core = Core::new(AppDirs { base: base.clone() });
        assert_eq!(core.scanner_ip(), None);
        core.set_scanner_ip(Ipv4Addr::new(192, 0, 2, 7)).unwrap();
        assert_eq!(core.scanner_ip(), Some(Ipv4Addr::new(192, 0, 2, 7)));
        core.clear_scanner_ip();
        assert_eq!(core.scanner_ip(), None);
        let _ = std::fs::remove_dir_all(&base);
    }
}
