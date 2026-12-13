//! The app's state: one scanner session, the scanned pages, settings and identity.
//!
//! Everything returns plain values or messages in the active language (see [`crate::i18n`]), so
//! the window layer only passes them on.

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
use crate::files::{NumberedName, file_name_with, numbered_stems, write_new, write_unique};
use crate::i18n::{self, Lang, t, tf};
use crate::messages::net_error;
use crate::profiles::{Format, Profile, new_id};
use crate::scansnap_profiles::{self, ImportError, Imported, Note};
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

/// A language of the user's without text recognition on this system, for the settings' hint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MissingOcrLanguage {
    /// Language tag, such as `de-DE`.
    pub tag: String,
    /// Its name in the system's display language.
    pub name: String,
}

/// The user's languages the system cannot read text in (Windows: no OCR language pack
/// installed); empty when nothing is missing and on other systems. Takes a moment: call it off
/// the async threads.
pub fn missing_ocr_languages() -> Vec<MissingOcrLanguage> {
    onyxscan_doc::ocr::missing_languages()
        .into_iter()
        .map(|l| MissingOcrLanguage {
            tag: l.tag,
            name: l.name,
        })
        .collect()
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
    /// ScanSnap Home profile file to import instead of the installed one (tests).
    scansnap_file: Option<PathBuf>,
}

/// A ScanSnap Home profile offered for import, with what differs as text in the active language.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ImportView {
    pub profile: Profile,
    pub notes: Vec<String>,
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
        other => Connection::Failed(net_error(other)),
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
        let mut settings = Settings::load(&dirs.base);
        if settings.ensure_profiles(
            default_names(settings.language.resolve())
                .each_ref()
                .map(String::as_str),
        ) && dirs.base.join("settings.json").is_file()
        {
            // an update from a version without profiles: keep the ids from now on
            let _ = settings.save(&dirs.base);
        }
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
            scansnap_file: None,
        }
    }

    /// Imports ScanSnap Home profiles from `file` instead of the installed ScanSnap Home (tests;
    /// the file is only read).
    pub fn with_scansnap_file(mut self, file: PathBuf) -> Core {
        self.scansnap_file = Some(file);
        self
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
            .map_err(|e| tf("error.update_backup", &[("error", &e.to_string())]))
    }

    /// Notes that an update replaces `version` now (read by the new version's first start).
    pub fn mark_update(&self, version: &str) -> Result<(), String> {
        crate::update_backup::write_marker(&self.dirs.base, version)
            .map_err(|e| tf("error.update_marker", &[("error", &e.to_string())]))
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

    /// Checks and stores new settings. The scan values go into the active profile; settings
    /// without profiles (an older backup) keep the current profiles.
    pub fn set_settings(&self, mut s: Settings) -> Result<(), String> {
        if s.profiles.is_empty() {
            let now = self.settings();
            s.profiles = now.profiles;
            s.profile = now.profile;
        }
        if s.active().is_none() {
            // keep the scan values, put them into the first profile
            if let Some(first) = s.profiles.first() {
                s.profile = first.id.clone();
            }
        }
        s.sync_active();
        self.store_settings(s)
    }

    fn store_settings(&self, s: Settings) -> Result<(), String> {
        check_settings(&s)?;
        s.save(&self.dirs.base)
            .map_err(|e| tf("error.settings_not_saved", &[("error", &e.to_string())]))?;
        *self.settings.lock().unwrap_or_else(|p| p.into_inner()) = s;
        Ok(())
    }

    /// Changes the settings with `f` and stores them; returns them.
    fn change(
        &self,
        f: impl FnOnce(&mut Settings) -> Result<(), String>,
    ) -> Result<Settings, String> {
        let mut s = self.settings();
        f(&mut s)?;
        self.store_settings(s.clone())?;
        Ok(s)
    }

    /// Makes the profile `id` the active one (the next scan and the panel's Scan button use it).
    pub fn select_profile(&self, id: &str) -> Result<Settings, String> {
        self.change(|s| {
            if s.select(id) {
                Ok(())
            } else {
                Err(t("profiles.gone"))
            }
        })
    }

    /// Stores `p`: replaces the profile with its id, or adds it at the end (with a new id) when
    /// there is none. The active profile's changes reach the scan values at once.
    pub fn save_profile(&self, mut p: Profile) -> Result<Settings, String> {
        p.name = p.name.trim().to_owned();
        if p.name.is_empty() {
            return Err(t("profiles.name_missing"));
        }
        if p.name_pattern.trim().is_empty() {
            p.name_pattern = Settings::default().name_pattern;
        }
        self.change(|s| {
            match s
                .profiles
                .iter_mut()
                .find(|q| !p.id.is_empty() && q.id == p.id)
            {
                Some(q) => *q = p.clone(),
                None => {
                    p.id = new_id();
                    s.profiles.push(p.clone());
                }
            }
            if s.profile == p.id {
                s.select(&p.id);
            }
            Ok(())
        })
    }

    /// Deletes the profile `id`; the last one is never deleted. When the active one goes, the
    /// first becomes active.
    pub fn delete_profile(&self, id: &str) -> Result<Settings, String> {
        self.change(|s| {
            if s.profiles.len() <= 1 {
                return Err(t("profiles.last"));
            }
            let before = s.profiles.len();
            s.profiles.retain(|p| p.id != id);
            if s.profiles.len() == before {
                return Err(t("profiles.gone"));
            }
            if s.active().is_none() {
                let first = s.profiles[0].id.clone();
                s.select(&first);
            }
            Ok(())
        })
    }

    /// Moves the profile `id` one place up (`up`) or down; at the edge nothing changes.
    pub fn move_profile(&self, id: &str, up: bool) -> Result<Settings, String> {
        self.change(|s| {
            let i = s
                .profiles
                .iter()
                .position(|p| p.id == id)
                .ok_or_else(|| t("profiles.gone"))?;
            let j = if up { i.checked_sub(1) } else { Some(i + 1) };
            if let Some(j) = j.filter(|j| *j < s.profiles.len()) {
                s.profiles.swap(i, j);
            }
            Ok(())
        })
    }

    /// Reads ScanSnap Home's profiles (only reads) and tells for each what differs, in the
    /// active language.
    pub fn read_scansnap_profiles(&self) -> Result<Vec<ImportView>, String> {
        let found = match &self.scansnap_file {
            Some(path) => std::fs::read_to_string(path)
                .map_err(|source| ImportError::Read {
                    path: path.clone(),
                    source,
                })
                .and_then(|xml| scansnap_profiles::parse(&xml, None)),
            None => scansnap_profiles::read_installed(),
        };
        // folders the import could not place lie below the built-in default folder: put them
        // below the folder in use instead
        let found =
            found.map(|list| rebase(list, &Profile::default().folder, &self.settings().folder));
        import_views(i18n::language(), found)
    }

    /// Takes over imported profiles: with `replace` they replace all profiles and the first
    /// becomes active, else they are added after the existing ones. Every profile gets a new id.
    pub fn apply_import(&self, profiles: Vec<Profile>, replace: bool) -> Result<Settings, String> {
        if profiles.is_empty() {
            return Err(t("import.none"));
        }
        let fallback = Settings::default().name_pattern;
        let list: Vec<Profile> = profiles
            .into_iter()
            .map(|mut p| {
                p.id = new_id();
                if p.name.trim().is_empty() {
                    p.name = t("import.no_name");
                }
                if p.name_pattern.trim().is_empty() {
                    p.name_pattern = fallback.clone();
                }
                p
            })
            .collect();
        self.change(|s| {
            if replace {
                let first = list[0].id.clone();
                s.profiles = list;
                s.select(&first);
            } else {
                s.profiles.extend(list);
            }
            Ok(())
        })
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
            .map_err(|e| tf("error.address_not_saved", &[("error", &e.to_string())]))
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
            Err(e) => return Connection::Failed(net_error(&e)),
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
            return Err(t("error.not_connected"));
        };
        match s.status().await {
            Ok(st) => Ok(st.button_requested()),
            Err(e) => {
                *slot = None;
                Err(net_error(&e))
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
                error: Some(t("error.scan_running")),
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
            Err(Error::Partial { pages, cause }) => (pages, Some(net_error(&cause))),
            Err(e) => {
                if matches!(e, Error::Unreachable(_) | Error::Timeout(_)) {
                    *slot = None;
                }
                (Vec::new(), Some(net_error(&e)))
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

    /// How many scanned pages are held (not yet discarded), for tests and diagnostics.
    pub fn held_pages(&self) -> usize {
        self.pages.lock().unwrap_or_else(|p| p.into_inner()).len()
    }

    /// The file name the next scan would get (`name` empty → from the pattern); `{nr}` counts
    /// past the files of the active profile's format already in its folder.
    pub fn suggested_name(&self) -> String {
        let s = self.settings();
        let t = now_local();
        let now = (t.year(), t.month().into(), t.day(), t.hour(), t.minute());
        let dir = &s.folder;
        match s.format() {
            Format::Pdf => file_name_with(&s.name_pattern, now, |n| {
                dir.join(format!("{n}.pdf")).exists()
            }),
            Format::Jpeg => file_name_with(&s.name_pattern, now, |n| {
                dir.join(format!("{n}.jpg")).exists() || dir.join(format!("{n}_01.jpg")).exists()
            }),
        }
    }

    /// Writes the pages in `order` (id, clockwise rotation) into the active profile's folder, as
    /// its format says: one PDF, or one JPEG per page (see [`save_pdf_in`](Self::save_pdf_in)).
    /// With text recognition switched on, each PDF page gets an invisible text layer (read off
    /// the async threads, as turned for the PDF); pages that cannot be read, or a system without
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
    /// last used ones. JPEG: one file per page in `order`; returns the first file. Several pages
    /// under a name made from a pattern with `{nr}` each take the next free number (like
    /// ScanSnap Home), other names get [`numbered_stems`](crate::files::numbered_stems).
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
        let format = self.settings().format();
        let ext = match format {
            Format::Pdf => "pdf",
            Format::Jpeg => "jpg",
        };
        let name = name
            .strip_suffix(&format!(".{ext}"))
            .unwrap_or(&name)
            .replace(['<', '>', ':', '"', '/', '\\', '|', '?', '*'], "_");
        let pages: Vec<(StoredPage, u16)> = {
            let map = self.pages.lock().unwrap_or_else(|p| p.into_inner());
            order
                .iter()
                .map(|(id, rotate)| {
                    map.get(id)
                        .map(|p| (p.clone(), *rotate))
                        .ok_or_else(|| t("error.page_gone"))
                })
                .collect::<Result<_, _>>()?
        };
        let path = match format {
            Format::Pdf => {
                let ocr = self.settings().ocr;
                let bytes = tokio::task::spawn_blocking(move || build_pdf(&pages, ocr))
                    .await
                    .map_err(|e| tf("error.pdf_failed", &[("error", &e.to_string())]))??;
                write_unique(folder, &name, "pdf", &bytes).map_err(|e| save_error(folder, &e))?
            }
            Format::Jpeg => {
                let files = tokio::task::spawn_blocking(move || build_jpegs(&pages))
                    .await
                    .map_err(|e| tf("error.jpeg_failed", &[("error", &e.to_string())]))??;
                let pattern = self.settings().name_pattern;
                let numbered = (files.len() > 1)
                    .then(|| NumberedName::parse(&pattern, &name))
                    .flatten();
                let mut first = None;
                match numbered {
                    // the name comes from the pattern: each page takes the next free number
                    Some(numbered) => {
                        let mut nr = numbered.number();
                        for bytes in &files {
                            let path = loop {
                                if nr >= numbered.number().saturating_add(10_000) {
                                    return Err(t("error.too_many_files"));
                                }
                                let stem = numbered.with(nr);
                                nr += 1;
                                if let Some(path) = write_new(folder, &stem, "jpg", bytes)
                                    .map_err(|e| save_error(folder, &e))?
                                {
                                    break path;
                                }
                            };
                            first.get_or_insert(path);
                        }
                    }
                    None => {
                        let stems = numbered_stems(&name, files.len());
                        for (stem, bytes) in stems.iter().zip(&files) {
                            let path = write_unique(folder, stem, "jpg", bytes)
                                .map_err(|e| save_error(folder, &e))?;
                            first.get_or_insert(path);
                        }
                    }
                }
                first.ok_or_else(|| t("error.page_gone"))?
            }
        };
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
            return Err(t("error.scan_running"));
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
            Identity::load(self.dirs.identity()).map_err(|e| net_error(&e))?
        } else {
            let mac =
                onyxscan_net::host::adapter_mac(ip).unwrap_or_else(onyxscan_net::host::random_mac);
            let id = Identity::generate(mac);
            std::fs::create_dir_all(&self.dirs.base).map_err(|e| e.to_string())?;
            id.save_new(self.dirs.identity())
                .map_err(|e| net_error(&e))?;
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
        .map_err(|e| net_error(&e))?;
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
            return Err(t("backup.wrong_folder"));
        }
        let identity = match std::fs::read_to_string(self.dirs.identity()) {
            Ok(text) => Some(
                serde_json::from_str::<serde_json::Value>(&text)
                    .map_err(|_| t("backup.identity_damaged"))?,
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
            tf("backup.not_written", &[("error", &e.to_string())])
        })
    }

    fn read_contents(from: &Path) -> Result<backup::Contents, String> {
        let text = std::fs::read_to_string(from).map_err(|e| {
            tf(
                "backup.unreadable",
                &[
                    ("path", &from.display().to_string()),
                    ("error", &e.to_string()),
                ],
            )
        })?;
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
            return Err(t("backup.identity_exists"));
        }
        let settings = c.settings.filter(|_| replace_settings);
        if let Some(s) = &settings {
            check_settings(s)?;
        }
        if let (IdentityPlan::Take, Some(id)) = (plan, &c.identity) {
            std::fs::create_dir_all(&self.dirs.base).map_err(|e| e.to_string())?;
            id.save_new(self.dirs.identity())
                .map_err(|e| net_error(&e))?;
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

/// Settings the app can work with (the scanner knows 150, 200, 300 and 600 dpi).
fn check_settings(s: &Settings) -> Result<(), String> {
    for dpi in std::iter::once(s.dpi).chain(s.profiles.iter().map(|p| p.dpi)) {
        if !matches!(dpi, 150 | 200 | 300 | 600) {
            return Err(tf("error.dpi", &[("dpi", &dpi.to_string())]));
        }
    }
    Ok(())
}

/// The names of the first profiles in `lang` (see [`crate::profiles::defaults_from`]).
pub fn default_names(lang: Lang) -> [String; 4] {
    [
        i18n::text(lang, "profile.document"),
        i18n::text(lang, "profile.gray"),
        i18n::text(lang, "profile.photo"),
        i18n::text(lang, "profile.simplex"),
    ]
}

/// Moves the folders the import placed below the default folder `from` (it found no folder of
/// its own for them) to the same place below `to`. Folders from ScanSnap Home stay as they are.
fn rebase(mut list: Vec<Imported>, from: &Path, to: &Path) -> Vec<Imported> {
    for i in &mut list {
        let placed = i
            .notes
            .iter()
            .any(|n| matches!(n, Note::HomeFolderUnknown | Note::DestinationNotFolder));
        if !placed {
            continue;
        }
        if let Ok(rest) = i.profile.folder.strip_prefix(from) {
            i.profile.folder = to.join(rest);
        }
    }
    list
}

/// ScanSnap Home's profiles as offered for import, with their notes in `lang`, or why they could
/// not be read.
pub fn import_views(
    lang: Lang,
    found: Result<Vec<Imported>, ImportError>,
) -> Result<Vec<ImportView>, String> {
    match found {
        Ok(list) => Ok(list
            .into_iter()
            .map(|i| ImportView {
                notes: i.notes.iter().map(|n| note_text(lang, n)).collect(),
                profile: i.profile,
            })
            .collect()),
        Err(ImportError::NotInstalled) => Err(i18n::text(lang, "import.not_found")),
        Err(ImportError::Read { path, source }) => Err(i18n::text_f(
            lang,
            "import.unreadable",
            &[
                ("path", &path.display().to_string()),
                ("error", &source.to_string()),
            ],
        )),
        Err(e) => Err(i18n::text_f(
            lang,
            "import.broken",
            &[("error", &e.to_string())],
        )),
    }
}

/// What differs from ScanSnap Home, as a sentence in `lang`.
pub fn note_text(lang: Lang, note: &Note) -> String {
    use crate::i18n::{text, text_f};
    match note {
        Note::MissingName => text(lang, "import.note.missing_name"),
        Note::AutoColorAsColor => text(lang, "import.note.auto_color_as_color"),
        Note::GrayUnverified => text(lang, "import.note.gray_unverified"),
        Note::BlackWhiteAsGray => text(lang, "import.note.black_white_as_gray"),
        Note::UnknownColorMode { code } => {
            text_f(lang, "import.note.unknown_color_mode", &[("code", code)])
        }
        Note::AutoResolution => text(lang, "import.note.auto_resolution"),
        Note::ResolutionRounded { from, to } => text_f(
            lang,
            "import.note.resolution_rounded",
            &[("from", &from.to_string()), ("to", &to.to_string())],
        ),
        Note::CardOrReceipt { doc_type } => {
            if doc_type == "card" {
                text(lang, "import.note.card")
            } else {
                text(lang, "import.note.receipt")
            }
        }
        Note::DestinationNotFolder => text(lang, "import.note.destination_not_folder"),
        Note::HomeFolderUnknown => text(lang, "import.note.home_folder_unknown"),
        Note::AutomaticFileName => text(lang, "import.note.automatic_file_name"),
        Note::FileNameApproximate => text(lang, "import.note.file_name_approximate"),
        Note::UnknownFormat { code } => {
            text_f(lang, "import.note.unknown_format", &[("code", code)])
        }
    }
}

/// A plain message for a failed save into `folder`.
fn save_error(folder: &Path, e: &std::io::Error) -> String {
    use std::io::ErrorKind;
    let f = folder.display().to_string();
    let f = f.as_str();
    match e.kind() {
        ErrorKind::NotFound => tf("error.folder_unreachable", &[("folder", f)]),
        ErrorKind::PermissionDenied => tf("error.folder_no_rights", &[("folder", f)]),
        // 183 ERROR_ALREADY_EXISTS / 267 ERROR_DIRECTORY: a file is in the way of the folder
        _ if matches!(e.raw_os_error(), Some(183 | 267))
            || e.kind() == ErrorKind::NotADirectory =>
        {
            tf("error.folder_blocked", &[("folder", f)])
        }
        _ => {
            let text = e.to_string();
            let text = match text.find(" (os error") {
                Some(i) => text[..i].to_owned(),
                None => text,
            };
            tf("error.save_failed", &[("folder", f), ("error", &text)])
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
    write_pdf(&pdf_pages).map_err(|e| tf("error.pdf_failed", &[("error", &e.to_string())]))
}

/// Each page as a JPEG turned upright (unturned pages are written as scanned).
fn build_jpegs(pages: &[(StoredPage, u16)]) -> Result<Vec<Vec<u8>>, String> {
    pages
        .iter()
        .map(|(p, turn)| {
            onyxscan_doc::page::turned_jpeg(&p.jpeg, *turn)
                .map_err(|e| tf("error.jpeg_failed", &[("error", &e.to_string())]))
        })
        .collect()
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
                .map(|(p, rotate)| {
                    scope.spawn(move || onyxscan_doc::read_text(&p.jpeg, *rotate, p.dpi))
                })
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
                    onyxscan_doc::orient::upright_rotation(&p.jpeg, opt.dpi)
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

/// A short message for a connection state in the active language.
pub fn connection_message(c: &Connection) -> String {
    match c {
        Connection::Connected => t("status.connected"),
        Connection::ProfileMissing => t("status.profile_missing"),
        Connection::NotPaired => t("status.not_paired"),
        Connection::NotSelected => t("status.not_selected"),
        Connection::Busy => t("status.busy"),
        Connection::NotFound => t("status.not_found"),
        Connection::Failed(m) => m.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scanners_resolutions_are_accepted() {
        for dpi in [150, 200, 300, 600] {
            let s = Settings {
                dpi,
                ..Settings::default()
            };
            assert!(check_settings(&s).is_ok(), "{dpi}");
        }
        let s = Settings {
            dpi: 250,
            ..Settings::default()
        };
        assert!(check_settings(&s).is_err());
    }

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
