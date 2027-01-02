//! The app's state: one scanner session, the scanned pages, settings and identity.
//!
//! Everything returns plain values or messages in the active language (see [`crate::i18n`]), so
//! the window layer only passes them on.

use std::collections::BTreeMap;
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use lectoscan_device::{AirScanLink, Background, Link, Other, SaneLink};
use lectoscan_doc::fields::{DocType, Fields};
use lectoscan_doc::kind::{Kind as DocKind, Look};
use lectoscan_doc::mrc::{Compression, Encoded};
use lectoscan_doc::ocr::OcrSystem;
use lectoscan_doc::tone::Tone;
use lectoscan_doc::{PdfDate, PdfMeta, PdfPage, Protection, TextLine, write_pdf_with};
use lectoscan_net::{
    Counters, Endpoint, Error, Identity, Inquiry, Model, Page, PanelProfile, ScanSettings, Session,
    Stop, Trigger, Trust,
};
use lectoscan_proto::model::Api;
use lectoscan_proto::scsi::Side;
use serde::Serialize;

use crate::after_save::AfterSave;
use crate::backup::{self, BackupFile, BackupInfo, IdentityPlan, ImportOutcome, ScannerEntry};
use crate::diag::{self, Environment, Log, folder_name};
use crate::extract;
use crate::feeder::{self, NetworkClient, PaperWatch};
use crate::files::{
    DocParts, NumberedName, file_name_with, numbered_stems, uses_doc_parts, with_doc_parts,
    write_new, write_unique,
};
use crate::glass::GlassWatch;
use crate::history::{self, Entry, History};
use crate::i18n::{self, Lang, t, tf};
use crate::legacy;
use crate::messages::net_error;
use crate::panel;
use crate::paperless;
use crate::profiles::{
    AUTOMATIC_DPI, ColorMode, Destination, Format, MAX_PANEL_ICON, MAX_SPLIT_PAGES, PdfProtection,
    Profile, SaveTarget, Split, UseFor, choose, clean_targets, derive_uses, new_id, same_folder,
};
use crate::scansnap_profiles::{self, ImportError, Imported, Note};
use crate::secrets::{Kind, SecretStore, SystemStore};
use crate::settings::{SanePaper, SaneScanner, Settings, UseScanner};
use crate::split::{self, Mark, Part, Piece, ScanPage};
use crate::usb::{self, Port, UsbLink};
use crate::{s3, webdav};

mod edit;
mod follow;
mod outbox;
mod raw_scans;
mod rescue;
mod review;
mod scanner_folders;
pub use outbox::Unsent;
pub use rescue::{RescueInfo, Shown};
pub use scanner_folders::{FolderView, ScannerFolders};
mod text_models;
pub use edit::{Frame, FrameView, MAX_FILE_MB};
pub use review::{
    FIELD_KEYS, FieldView, MarkView, PageMark, PageMarks, ReviewView, parse_amount, parse_date,
};

/// Sheets after which a roller set (pick and brake roller) of the iX1600 is to be changed.
pub const ROLLER_SET_SHEETS: u32 = 200_000;
/// From this page count on the main window reminds of the roller set.
pub const ROLLER_DUE_SOON: u32 = 190_000;

/// Whether the roller set is due soon by `total` pages. Until the counter of the roller set is
/// known (see `lectoscan_proto::scsi::Counters`), the total since the scanner was new counts.
pub fn roller_due_soon(total: u32) -> bool {
    total >= ROLLER_DUE_SOON
}

/// Where the app keeps its files (`settings.json`, `identity.json`, `scanner.json`, `backups/`).
#[derive(Debug, Clone)]
pub struct AppDirs {
    /// The app folder (see [`AppDirs::standard`]).
    pub base: PathBuf,
}

impl AppDirs {
    /// Windows: `%APPDATA%\Lectoscan`; macOS: `~/Library/Application Support/Lectoscan`;
    /// Linux: `~/.config/lectoscan` (or `$XDG_CONFIG_HOME`).
    pub fn standard() -> AppDirs {
        #[cfg(windows)]
        let base = std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .or_else(dirs::config_dir)
            .unwrap_or_else(|| PathBuf::from("."))
            .join("Lectoscan");
        #[cfg(target_os = "macos")]
        let base = dirs::config_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("Lectoscan");
        #[cfg(not(any(windows, target_os = "macos")))]
        let base = dirs::config_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("lectoscan");
        AppDirs { base }
    }

    fn identity(&self) -> PathBuf {
        self.base.join("identity.json")
    }

    /// The folder of the log files: `logs` in the app folder; on macOS for the standard app
    /// folder `~/Library/Logs/Lectoscan`, where the Console app finds them.
    pub fn logs(&self) -> PathBuf {
        #[cfg(target_os = "macos")]
        if self.base == AppDirs::standard().base
            && let Some(home) = dirs::home_dir()
        {
            return home.join("Library").join("Logs").join("Lectoscan");
        }
        self.base.join("logs")
    }

    fn scanner(&self) -> PathBuf {
        self.base.join("scanner.json")
    }

    /// The model seen last (see `Core::remember_model`).
    fn model(&self) -> PathBuf {
        self.base.join("model.json")
    }

    /// There when the scanner's own messages reach this computer (see `Core::with_rest`).
    fn heard(&self) -> PathBuf {
        self.base.join("scanner-tells")
    }

    /// The iX2500 scanners this computer knows: pinned key and approval (see
    /// [`lectoscan_net::Trust`]).
    fn ix2500(&self) -> PathBuf {
        self.base.join("ix2500.json")
    }

    /// The iX500, iX100 and iX110 scanners this computer knows: the host ID they accepted (see
    /// [`lectoscan_net::ix500::Access`]).
    fn ix500(&self) -> PathBuf {
        self.base.join("ix500.json")
    }
}

/// Result of trying to reach the scanner.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", content = "message", rename_all = "snake_case")]
pub enum Connection {
    /// A session is open.
    Connected,
    /// A session is open, but Lectoscan is selected on the panel and has no profile there: the
    /// panel answers Scan with "Das Gerät antwortet nicht". Pairing again writes the profile.
    ProfileMissing,
    /// No identity yet: the setup has to pair first.
    NotPaired,
    /// Lectoscan is not the user selected on the panel.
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

/// The languages wanted for text recognition that the system cannot read (the chosen ones, or
/// automatically the user's languages; Windows: no OCR language pack installed); empty when
/// nothing is missing. Takes a moment: call it off the async threads.
pub fn missing_ocr_languages() -> Vec<MissingOcrLanguage> {
    lectoscan_doc::ocr::missing_languages()
        .into_iter()
        .map(|l| MissingOcrLanguage {
            tag: l.tag,
            name: l.name,
        })
        .collect()
}

/// A language the system's text recognition can read, for the settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OcrLanguageView {
    /// Windows language tag (`de-DE`) or Tesseract code (`deu`), as stored in the settings.
    pub tag: String,
    /// Its name (Windows: in the system's display language; Tesseract: the code).
    pub name: String,
}

/// The text recognition's languages for the settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OcrLanguages {
    /// What reads the text: `windows`, `macos` (Vision), `tesseract`, or `missing` (no
    /// Tesseract installed).
    pub system: &'static str,
    /// The installed languages.
    pub installed: Vec<OcrLanguageView>,
    /// The wanted languages that are not installed (see [`missing_ocr_languages`]).
    pub missing: Vec<MissingOcrLanguage>,
}

/// Loads the system's text recognition in the background so that the first scan does not wait
/// for it (macOS' Vision prepares its recogniser once per program version, about 20 s; see
/// `lectoscan_doc::ocr::warm_up`). Logs how long that took when it was noticeable.
pub fn warm_up_text_recognition(log: Arc<Log>) {
    std::thread::spawn(move || {
        if let Some(took) = lectoscan_doc::ocr::warm_up()
            && took >= Duration::from_secs(1)
        {
            log.info(format!(
                "text recognition loaded in {:.1} s (once per program version)",
                took.as_secs_f32()
            ));
        }
    });
}

/// The installed text recognition languages and the missing ones (asked anew: a language may
/// have been installed meanwhile). Takes a moment: call it off the async threads.
pub fn ocr_languages() -> OcrLanguages {
    let (system, list) = lectoscan_doc::ocr::installed_languages();
    OcrLanguages {
        system: match system {
            OcrSystem::Windows => "windows",
            OcrSystem::Vision => "macos",
            OcrSystem::Tesseract => "tesseract",
            OcrSystem::Missing => "missing",
        },
        installed: list
            .into_iter()
            .map(|l| OcrLanguageView {
                tag: l.tag,
                name: l.name,
            })
            .collect(),
        missing: missing_ocr_languages(),
    }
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
    /// Whether somebody left it in or out before Lectoscan ended (see [`Core::keep_edits`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keep: Option<bool>,
}

/// The pages to save in this order with their turns: blank pages are left out with
/// `drop_blank`, unless every page is blank (then the scan had a reason).
pub fn save_order(pages: &[PageInfo], drop_blank: bool) -> Vec<(u64, u16)> {
    let keep_all = !drop_blank || pages.iter().all(|p| p.blank);
    pages
        .iter()
        .filter(|p| p.keep.unwrap_or(keep_all || !p.blank))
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
    /// Id of the profile whose values the scan used (the active one when it started); saving
    /// a button scan uses it even when another profile is chosen meanwhile.
    pub profile: String,
    /// The person cancelled it. Without pages that is no error; with pages `error` says that
    /// those are kept.
    pub cancelled: bool,
}

impl ScanResult {
    /// A scan that brought nothing.
    fn nothing(error: Option<String>, profile: String) -> ScanResult {
        ScanResult {
            pages: Vec::new(),
            error,
            profile,
            cancelled: false,
        }
    }
}

/// How a scan starts that the person can cancel (see [`Core::scan_until`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScanBy {
    /// From the computer, with the active profile.
    Pc,
    /// The Scan button on the scanner.
    Button,
    /// Paper was put into the feeder (see [`Core::paper_profile`]).
    Paper,
    /// From the computer, with the profile of this id.
    Profile(String),
}

/// Scan values asked for by another program, such as an eSCL/AirScan client (see
/// [`Core::scan_values`]). The pages are cut to the paper and turned upright as in the app; the
/// profiles, their file names and their splitting play no part.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScanValues {
    pub dpi: u16,
    pub mode: ColorMode,
    pub duplex: bool,
    /// Photos: no background cleaning and no straightening by text lines.
    pub photo: bool,
}

/// The id of the stand-in profile a [`ScanValues`] scan runs with.
const VALUES_PROFILE: &str = "scan-values";

impl ScanValues {
    /// `base` with these values and one stand-in profile, which neither splits nor reads the
    /// document for a file name.
    fn settings(&self, base: &Settings) -> Settings {
        let profile = Profile {
            id: VALUES_PROFILE.to_owned(),
            dpi: self.dpi,
            color: self.mode,
            duplex: self.duplex,
            // a JPEG profile counts as photos (see `Profile::is_document`)
            format: if self.photo {
                Format::Jpeg
            } else {
                Format::Pdf
            },
            name_pattern: String::new(),
            split: Split::Off,
            ..Profile::default()
        };
        Settings {
            dpi: self.dpi,
            color: self.mode.is_colour(),
            duplex: self.duplex,
            crop: true,
            auto_rotate: true,
            name_pattern: String::new(),
            profile: profile.id.clone(),
            profiles: vec![profile],
            ..base.clone()
        }
    }
}

/// What a status poll saw (see [`Core::poll`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Poll {
    /// Nothing to do.
    Idle,
    /// The panel's Scan button was pressed.
    Button,
    /// Paper was put into the feeder and rested there; a profile scans as soon as paper is in.
    Paper,
}

/// What [`Core::sync_panel`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PanelSync {
    /// Nothing to do.
    Idle,
    /// The profiles changed a moment ago: written once the changes stop.
    Waiting,
    /// The panel shows the profiles already; nothing written.
    InSync,
    /// Lectoscan is not the user selected on the panel; nothing written.
    NotSelected,
    /// Written. The session was closed for it; the next connect opens a new one.
    Written,
    /// Reading or writing failed, with the reason in English (as logged). The same profiles are
    /// not tried again until they change.
    Failed(String),
}

/// The app's profiles on the scanner's panel (see [`Core::sync_panel`]).
#[derive(Debug, Default)]
struct PanelState {
    /// When the profiles last changed, while not written yet.
    changed: Option<Instant>,
    /// The user list read when the session opened: compared once with the profiles.
    seen: Option<serde_json::Value>,
    /// The profiles the panel shows, as last written or found there.
    shown: Option<Vec<PanelProfile>>,
    /// Profiles whose writing failed: not tried again until they change.
    failed: Option<Vec<PanelProfile>>,
    /// Profiles written, but not found in a list read since. Still missing in the next one, the
    /// scanner did not keep them: writing them again at every connect would never end.
    unconfirmed: Option<Vec<PanelProfile>>,
    /// The scanner could not open a shared folder it should save to by itself (for the settings).
    folder_error: Option<String>,
}

/// Result of pairing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PairOutcome {
    /// The Lectoscan profile was written (only once Lectoscan is selected on the panel).
    pub profile_written: bool,
}

#[derive(Clone)]
struct StoredPage {
    /// Shared, so saving can work on the pages without holding the lock. A black and white page
    /// has a grey JPEG (shown, read, saved as JPEG file)…
    jpeg: Arc<[u8]>,
    /// …and its black and white image as CCITT Group 4 for the PDF.
    ccitt: Option<Arc<[u8]>>,
    width: u32,
    height: u32,
    dpi: u16,
    /// What the first page of its scan says about the document, for the file name (with a
    /// profile that splits: what each page says, as each may start a document).
    doc: Option<Arc<Fields>>,
    /// The scan (counted in this run) and sheet it came from…
    sheet: (u64, u32),
    /// …and its side (`front` or `back`).
    side: &'static str,
    /// The document between separator sheets it belongs to (see [`split::find_separators`]).
    part: u64,
    /// The name a separator code gave that document.
    part_name: Option<Arc<str>>,
    /// What the document is when it starts with this page (automatic profile only).
    kind: Option<DocKind>,
    /// The page as scanned and how it was prepared: saved with another profile's processing
    /// (automatic profile), it is prepared again from this; cut again by hand from it (see
    /// [`Core::recrop`]). Held as long as the page; `None` only when its preparation crashed.
    raw: Option<Raw>,
    /// When it was scanned (the PDF's creation time).
    scanned: time::OffsetDateTime,
    /// The scanner it came from; `None` when added from a file or not known.
    scanner: Option<&'static Model>,
    /// What the review needs: corrections, a business card read, another text language, hints.
    review: review::Review,
    /// The scanned pages it was made from, on the disk until it is discarded (see
    /// [`crate::rescue`]).
    kept: Vec<crate::rescue::Key>,
    /// Its own file is among them (the others are of separator sheets before it).
    on_disk: bool,
    /// That file; two for a page joined from two.
    own: Vec<crate::rescue::Key>,
    /// How it was joined from two.
    joint: Option<Arc<crate::rescue::Joint>>,
}

/// A page as the scanner sent it, kept so it can be prepared again another way.
#[derive(Clone)]
struct Raw {
    jpeg: Arc<[u8]>,
    /// How the page was prepared from it.
    made_with: lectoscan_doc::page::Options,
    /// The frame the user cut it with, instead of the automatic cut (see [`Core::recrop`]).
    frame: Option<lectoscan_doc::edit::Frame>,
}

/// A prepared page for [`Core::store`].
struct StoredScan {
    page: Page,
    /// Clockwise turn that makes it readable.
    turn: u16,
    blank: bool,
    /// What it says about the document.
    fields: Option<Fields>,
    /// Its black and white image.
    ccitt: Option<Vec<u8>>,
    /// Its document between separator sheets, numbered in the scan (see [`Mark::Doc`]).
    part: u32,
    part_name: Option<Arc<str>>,
    kind: Option<DocKind>,
    raw: Option<Raw>,
    /// The business card read from it (first page, profiles that write contacts).
    card: Option<lectoscan_doc::card::Card>,
    /// Hints about it.
    marks: Vec<PageMark>,
    /// Its files (see [`StoredPage::kept`]).
    kept: Vec<crate::rescue::Key>,
    /// Its own file, which is among them (the others are of separator sheets before it).
    own: Option<crate::rescue::Key>,
}

/// How a scan was started: for the scanner (see [`Trigger`]) and the log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Start {
    Pc,
    Button,
    /// Paper was put into the feeder (see [`Core::poll`]); the scanner sees a scan from the PC.
    Paper,
}

impl Start {
    fn trigger(self) -> Trigger {
        match self {
            Start::Button => Trigger::Button,
            Start::Pc | Start::Paper => Trigger::Pc,
        }
    }
}

impl From<Trigger> for Start {
    fn from(t: Trigger) -> Start {
        match t {
            Trigger::Pc => Start::Pc,
            Trigger::Button => Start::Button,
        }
    }
}

/// How long connecting goes on once the person cancelled the scan: in this time it usually ends
/// by itself, and the connection is there for the next scan.
const CONNECT_GRACE: Duration = Duration::from_secs(3);
/// How long a scanner that went silent in a cancelled scan is asked to let go of it, before the
/// connection is given up.
const RELEASE_WAIT: Duration = Duration::from_secs(15);
const RELEASE_AGAIN: Duration = Duration::from_secs(1);
/// The page counters after a cancelled scan: the person waits to go on.
const COUNTERS_CANCELLED: Duration = Duration::from_secs(2);

/// How long a scan for a device in the network waits for another sheet (iX100): that device waits for
/// an answer all the time and may give up.
const NETWORK_SHEET_WAIT: Duration = Duration::from_secs(10);
const CANCELLED_EARLY: &str = "scan cancelled before a page was scanned";

/// The connection while somebody uses it.
type Slot = tokio::sync::OwnedMutexGuard<Option<Link>>;

/// Whether an error after the person cancelled says more than that: what the scanner itself
/// reports does, a connection that ended does not.
fn worth_telling(e: &Error) -> bool {
    matches!(e, Error::Scanner(s) if !s.is_feeder_empty()) || matches!(e, Error::Overlap { .. })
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
    settings: Arc<Mutex<Settings>>,
    session: Arc<tokio::sync::Mutex<Option<Link>>>,
    /// The USB ports looked at before the network; `None`: Wi-Fi only.
    usb: Option<Arc<dyn Port>>,
    /// The running programs that talk to a scanner on USB too.
    rivals: Box<dyn Fn() -> Vec<String> + Send + Sync>,
    /// The last answer of [`usb_rival`](Core::usb_rival).
    rival_seen: Mutex<Option<(Instant, Option<&'static str>)>>,
    /// A scan and a repair that closes the scanner session must never overlap.
    scanner_use: tokio::sync::RwLock<()>,
    /// Address and serial number (or model, see [`who`]) of the scanners the last search found.
    found: Mutex<Vec<(Ipv4Addr, String)>>,
    /// The scanner is used over USB (its model there), or was last.
    usb_model: Mutex<Option<&'static Model>>,
    /// The two identities in the last backup preview. Neither goes to the window.
    identity_preview: Mutex<Option<(Identity, Identity)>>,
    scanning: AtomicBool,
    /// The Scan button was pressed while a scan's last pages arrived or were saved: for the next
    /// stack, if there is one (see [`Core::poll`]).
    pressed_early: AtomicBool,
    /// A scan started with the Scan button was cancelled and may not have reached the scanner,
    /// which then still shows the press.
    press_cancelled: AtomicBool,
    /// Whether the scanner is left alone while nobody uses it (see [`Core::with_rest`]).
    rest: Option<Mutex<Rest>>,
    /// Paper in the feeder as the last status poll said: 0 not polled yet, 1 no, 2 yes.
    paper: AtomicU8,
    /// When paper put into the feeder starts a scan (see [`Core::poll`]).
    paper_watch: Mutex<PaperWatch>,
    /// The AirScan device using the scanner, if any: paper put in then is left to it.
    network_client: Mutex<NetworkClient>,
    /// Set when the session opened: Lectoscan is selected on the panel but has no profile.
    profile_missing: AtomicBool,
    /// Set when an iX500, iX100 or iX110 refused its Wi-Fi password: the setup asks for it.
    password_wanted: AtomicBool,
    /// Set when the session opened: the scanner shows this computer with the app's old name
    /// Onyxscan (see [`Core::rename_on_panel`]).
    old_panel_name: AtomicBool,
    pages: Mutex<BTreeMap<u64, StoredPage>>,
    next_id: AtomicU64,
    /// Scans in this run, to tell their sheets apart.
    scans: AtomicU64,
    /// The document between separator sheets the last scan ended in, and the last number given
    /// to one: a scan that does not start with a separator sheet continues that document.
    parts: Mutex<(u64, u64)>,
    /// When the network was last searched for a scanner that moved to another address.
    last_search: Mutex<Option<Instant>>,
    /// ScanSnap Home profile file to import instead of the installed one (tests).
    scansnap_file: Option<PathBuf>,
    /// What happened, redacted (see [`crate::diag`]).
    log: Arc<Log>,
    /// Model and firmware of the scanner, once a session told them.
    device: Mutex<Option<Inquiry>>,
    /// The model profile of the scanner (what differs on the wire), once a session opened.
    model: Mutex<Option<&'static Model>>,
    /// The scanner's page counters as last read (when a session opened, after each scan).
    counters: Mutex<Option<Counters>>,
    /// The connection state seen last, to log changes only.
    last_conn: Mutex<Option<Connection>>,
    /// The profiles on the scanner's panel.
    panel: Mutex<PanelState>,
    /// How long profile changes must rest before they are written to the panel.
    panel_delay: Duration,
    /// Where the profiles' PDF passwords and Paperless-ngx tokens are kept (see
    /// [`crate::secrets`]).
    secrets: Arc<dyn SecretStore>,
    /// Longest time for an upload to Paperless-ngx or a WebDAV server.
    paperless_timeout: Duration,
    /// The documents saved last (see [`crate::history`]).
    history: Arc<Mutex<History>>,
    /// The connected scanner has a glass.
    has_glass: AtomicBool,
    /// The last scan was the page on it.
    on_glass: AtomicBool,
    /// Its feeder reads one side only.
    one_side: AtomicBool,
    /// What it says about itself (see [`Other::tells`]).
    tells: Mutex<Vec<String>>,
    /// Finds network scanners in tests, instead of the real search.
    network_search: Option<NetworkSearch>,
    /// When another maker's network scanner was last asked whether paper is in.
    other_asked: Mutex<Option<Instant>>,
    /// The raw scans kept of them; `None` where the user cannot choose that (see
    /// [`Core::with_raw_scans`]).
    raw_scans: Option<Arc<crate::raw_scans::RawScans>>,
    /// The scanned pages on the disk until they are saved; `None` where nobody would open them
    /// again (see [`Core::with_rescue`]).
    rescue: Option<Arc<crate::rescue::Rescue>>,
    /// Scans written there in this run.
    rescue_scans: AtomicU64,
    /// The finished documents a place has not taken yet; `None` where nobody sends them (see
    /// [`Core::with_outbox`]).
    outbox: Option<outbox::Sender>,
    /// The PaddleOCR models' folder (desktop app only).
    text_models: Option<crate::text_models::TextModels>,
    /// Finished PDFs that get their text.
    pdf_text: crate::pdf_text::PdfText,
    /// They are being fetched.
    fetching_models: AtomicBool,
    /// Held while a receipts list is read and written back: one change at a time.
    receipts_lock: Mutex<()>,
    /// Told whenever that list changed (the tray menu and the windows follow).
    history_listener: Mutex<Option<HistoryListener>>,
    /// The log said that the text recognition wanted is not there (once, until it reads again;
    /// see [`Core::note_text_run`]).
    ocr_missing_told: AtomicBool,
    /// Dark streaks on the last sheets (see [`crate::glass`]).
    glass: Mutex<GlassWatch>,
}

/// What [`Core::on_history_change`] calls.
type HistoryListener = Arc<dyn Fn() + Send + Sync>;

/// What writing a document's files did (see `Core::write_files`).
struct Written {
    saved: Saved,
    /// Every file written into the main folder (or the first folder that took it): the PDF, or
    /// each JPEG; none for a PDF sent to Paperless-ngx only. The copies are in `saved`.
    files: Vec<PathBuf>,
    /// The name the document was saved under.
    name: String,
    /// The PDF's text layer was read (text recognition on and there).
    text: bool,
    /// What did not arrive everywhere (see [`Core::keep_undelivered`]).
    undelivered: Option<outbox::Undelivered>,
}

/// Whether the scanner is used (see [`Core::with_rest`]).
struct Rest {
    /// When it was used last.
    used: Instant,
    /// It is left alone.
    quiet: bool,
    /// Its own messages arrive here, now or in an earlier run: no firewall is in the way.
    heard: bool,
    /// When the last one arrived.
    told: Option<Instant>,
    /// The status showed a press of the Scan button without a message.
    unheard: Option<Instant>,
    /// It answered the keep-alive before it was left alone: only then its silence says something.
    answers: bool,
    /// It is left alone when it was not used for this long.
    after: Duration,
    /// See [`REST_SILENCE`].
    silence: Duration,
}

/// Between two questions to a network scanner whether paper is in.
const OTHER_PAUSE: Duration = Duration::from_secs(2);
/// See [`Rest::after`].
const REST_AFTER: Duration = Duration::from_secs(120);
/// A press and its message belong together when they come within this time.
const REST_TOLD: Duration = Duration::from_secs(5);
/// …and asked again when it does not even answer the keep-alive for this long.
const REST_SILENCE: Duration = Duration::from_secs(30);

/// What saving a scan split into several documents did (see [`Core::save_parts_as`]).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct SavedParts {
    /// What saving each document did, in order; at least one.
    pub parts: Vec<Saved>,
    /// The pages saved: those of the documents in `parts`. The others stay held.
    pub done: Vec<u64>,
    /// Why the next document could not be saved, in the user's language, saying how many were;
    /// that one and the rest stay unsaved, so saving them can be tried again.
    pub error: Option<String>,
}

/// A document of a scan with the automatic profile: what it was recognised as and the profile
/// it is saved with (see [`Core::auto_docs`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AutoDoc {
    /// Its pages, in order.
    pub pages: Vec<u64>,
    /// What it is: `document`, `receipt`, `card` or `photo`.
    pub kind: &'static str,
    /// That in the user's language.
    pub kind_name: String,
    /// The id of the profile it is saved with (see [`crate::profiles::choose`]); empty when
    /// there is none.
    pub profile: String,
    /// That profile's name.
    pub profile_name: String,
    /// Where that profile saves, in the user's language (see [`targets_text`]).
    pub targets: String,
}

/// The key of a kind of document, as [`AutoDoc::kind`] gives it.
pub fn kind_key(kind: DocKind) -> &'static str {
    match kind {
        DocKind::Document => "document",
        DocKind::Receipt => "receipt",
        DocKind::Card => "card",
        DocKind::Photo => "photo",
    }
}

/// A kind of document in the user's language.
pub fn kind_name(kind: DocKind) -> String {
    match kind {
        DocKind::Document => t("auto.kind.document"),
        DocKind::Receipt => t("auto.kind.receipt"),
        DocKind::Card => t("auto.kind.card"),
        DocKind::Photo => t("auto.kind.photo"),
    }
}

/// A folder as the windows name it among targets: its last part (the whole path for a drive).
fn short_folder(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

/// The targets `p` actually saves to: JPEGs never go to Paperless-ngx, and without a folder
/// among the targets they go into the main folder.
fn effective_targets(p: &Profile) -> Vec<SaveTarget> {
    let mut p = p.clone();
    p.fix_targets();
    if p.format == Format::Jpeg {
        p.targets.retain(|t| *t != SaveTarget::Paperless);
        if p.targets.is_empty() {
            p.targets.push(SaveTarget::folder(p.folder.clone()));
        }
    }
    p.targets
}

/// Where the profile `p` saves, in the user's language: its folders by name and Paperless-ngx,
/// in order (for the automatic profile's documents).
pub fn targets_text(p: &Profile) -> String {
    effective_targets(p)
        .iter()
        .map(|target| match target {
            SaveTarget::Folder { path } => short_folder(path),
            SaveTarget::Paperless => t("targets.paperless"),
            SaveTarget::Webdav => t("targets.webdav"),
            SaveTarget::S3 => t("targets.s3"),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// A target to tick before saving, when the profile asks after the scan (see
/// [`Core::target_choices`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TargetChoice {
    pub target: SaveTarget,
    /// What the window shows: the folder's name, or Paperless-ngx.
    pub name: String,
    /// The folder's whole path; empty for Paperless-ngx.
    pub path: String,
    /// Ticked: as chosen last, else the profile's own targets.
    pub on: bool,
    /// One of the profile's own targets (else a further folder from the settings or one chosen
    /// before).
    pub own: bool,
}

/// New secrets for a profile from its editor; `None` or empty keeps the stored one.
#[derive(Debug, Clone, Copy, Default)]
pub struct NewSecrets<'a> {
    /// The password its PDFs get.
    pub password: Option<&'a str>,
    /// Paperless-ngx's API token.
    pub token: Option<&'a str>,
    /// The WebDAV server's password.
    pub webdav_password: Option<&'a str>,
    /// The secret key of the S3 storage.
    pub s3_secret: Option<&'a str>,
}

/// What saving did.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct Saved {
    /// The file on this PC (the first one of several JPEGs); `None` when the PDF went to
    /// Paperless-ngx only.
    pub path: Option<PathBuf>,
    /// The id of the task Paperless-ngx consumes the PDF with, when it took it.
    pub paperless_task: Option<String>,
    /// Correspondent, document type or tag names Paperless-ngx does not know (left out).
    pub paperless_missing: Vec<String>,
    /// Names the token's user may not look up in Paperless-ngx (left out).
    pub paperless_not_allowed: Vec<String>,
    /// Why sending to Paperless-ngx failed, in the user's language; the PDF is kept at `path`.
    pub paperless_error: Option<String>,
    /// Where the document lies on the WebDAV server, below the profile's address (each JPEG
    /// page), when it was uploaded.
    pub webdav: Vec<String>,
    /// Why uploading it failed, in the user's language; the document is kept at `path`.
    pub webdav_error: Option<String>,
    /// Where the document lies in the S3 bucket (each JPEG page), when it was uploaded.
    pub s3: Vec<String>,
    /// Why uploading it failed, in the user's language; the document is kept at `path`.
    pub s3_error: Option<String>,
    /// What reading the document as a receipt or business card gave (the line added to the
    /// receipts list, the contact saved, or why not), in the user's language.
    pub extract_notes: Vec<String>,
    /// The copies in the profile's other folders (each JPEG page), under the same name.
    pub copies: Vec<PathBuf>,
    /// The folders that could not be written, each with why, in the user's language; the
    /// other targets took the document.
    pub target_errors: Vec<String>,
    /// Every file written into the main folder (the PDF, or each JPEG page); none for a PDF
    /// sent to Paperless-ngx only. What is done after saving works on these.
    pub files: Vec<PathBuf>,
    /// How many pages the document has.
    pub pages: usize,
    /// The id of the profile it was saved with (for the automatic profile: the document's
    /// own), whose action after saving applies (see [`crate::after_save`]).
    pub profile: String,
    /// The receipts list and the contact, for when the document is renamed or moved later.
    #[serde(skip)]
    pub extras: history::Extras,
    /// How many places that did not take it get it later: Lectoscan keeps it and tries again by
    /// itself…
    pub waiting: usize,
    /// …and how many only after the user has put something right.
    pub asks: usize,
    /// No place took it so far; it is only kept by Lectoscan, for the places above.
    pub nowhere: bool,
}

impl Saved {
    /// What to say besides the path, in the active language: the folders that could not be
    /// written; sent to Paperless-ngx (with the task id and the names left out), or why not and
    /// that the PDF stayed on this PC; then what reading a receipt or business card gave. `None`
    /// for a file saved where the profile says without anything to add.
    pub fn note(&self) -> Option<String> {
        self.note_with(false)
    }

    /// The same for the windows, whose title already says "Not saved everywhere": the folders
    /// that could not be written without that lead-in.
    pub fn window_note(&self) -> Option<String> {
        self.note_with(true)
    }

    fn note_with(&self, under_title: bool) -> Option<String> {
        let mut parts: Vec<String> = self
            .target_errors
            .iter()
            .map(|e| {
                if under_title {
                    tf("save.target_failed_shown", &[("error", e)])
                } else if self.nowhere {
                    tf("save.nowhere", &[("error", e)])
                } else {
                    tf("save.target_failed", &[("error", e)])
                }
            })
            .collect();
        if let Some(e) = &self.paperless_error {
            parts.push(if self.nowhere {
                tf("paperless.not_sent", &[("error", e)])
            } else {
                tf("paperless.kept_local", &[("error", e)])
            });
        } else if let Some(task) = &self.paperless_task {
            let mut text = tf("paperless.sent", &[("task", task)]);
            if !self.paperless_missing.is_empty() {
                text.push(' ');
                text.push_str(&tf(
                    "paperless.missing",
                    &[("names", &self.paperless_missing.join(", "))],
                ));
            }
            if !self.paperless_not_allowed.is_empty() {
                text.push(' ');
                text.push_str(&tf(
                    "paperless.not_allowed",
                    &[("names", &self.paperless_not_allowed.join(", "))],
                ));
            }
            parts.push(text);
        }
        if let Some(e) = &self.webdav_error {
            // another place may have taken it when no folder could
            parts.push(if self.path.is_some() {
                tf("webdav.kept_local", &[("error", e)])
            } else {
                tf("webdav.not_sent", &[("error", e)])
            });
        } else if !self.webdav.is_empty() {
            parts.push(tf("webdav.sent", &[("file", &self.webdav.join(", "))]));
        }
        if let Some(e) = &self.s3_error {
            parts.push(if self.path.is_some() {
                tf("s3.kept_local", &[("error", e)])
            } else {
                tf("s3.not_sent", &[("error", e)])
            });
        } else if !self.s3.is_empty() {
            parts.push(tf("s3.sent", &[("file", &self.s3.join(", "))]));
        }
        if self.waiting > 0 {
            parts.push(t("unsent.again"));
        }
        if self.asks > 0 {
            parts.push(t("unsent.asks"));
        }
        parts.extend(self.extract_notes.iter().cloned());
        (!parts.is_empty()).then(|| parts.join(" "))
    }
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
/// Several quick profile edits are written to the panel together, this long after the last one.
const PANEL_DELAY: Duration = Duration::from_secs(3);
/// Longest wait for the scanner to name the profile chosen on its panel.
const PANEL_WAIT: Duration = Duration::from_secs(5);
/// Longest wait for the user list while comparing it with the profiles.
const LIST_WAIT: Duration = Duration::from_secs(10);

/// Whether it is time to search the network again (see [`SEARCH_EVERY`]).
fn search_due(last: Option<Instant>, now: Instant) -> bool {
    last.is_none_or(|t| now.saturating_duration_since(t) >= SEARCH_EVERY)
}

/// What a scanner on the network is told by again: its serial number, or its model where it does
/// not say one.
fn who(f: &lectoscan_net::Found) -> Option<String> {
    let model = || f.reply.known_model().map(|m| m.short.to_owned());
    f.reply.serial().or_else(model)
}

/// The model kept in `model.json` by an earlier run, if it names a known one.
fn remembered_model(dirs: &AppDirs) -> Option<&'static Model> {
    let text = std::fs::read_to_string(dirs.model()).ok()?;
    let v: serde_json::Value = serde_json::from_str(&text).ok()?;
    known_model(v.get("model")?.as_str()?)
}

/// The model with the short name `short` ("iX1600").
fn known_model(short: &str) -> Option<&'static Model> {
    lectoscan_proto::model::KNOWN
        .into_iter()
        .find(|m| m.short == short)
}

fn connection_of(e: &Error) -> Connection {
    match e {
        Error::NotSelected => Connection::NotSelected,
        // an iX2500 without an approval stored here: the setup pairs it
        Error::NotPaired => Connection::NotPaired,
        // an iX500 that refuses its Wi-Fi password: the setup asks for it
        Error::Password { .. } => Connection::NotPaired,
        // an iX1300 never set up with ScanSnap Home: the setup says what to do
        Error::NoHostId => Connection::NotPaired,
        Error::Busy => Connection::Busy,
        Error::Unreachable(_) | Error::Timeout(_) => Connection::NotFound,
        other => Connection::Failed(net_error(other)),
    }
}

fn now_local() -> time::OffsetDateTime {
    time::OffsetDateTime::now_local().unwrap_or_else(|_| time::OffsetDateTime::now_utc())
}

/// Where and how a save writes: the active profile's values or another profile's.
#[derive(Debug, Clone)]
struct Target {
    /// The main folder: the file name pattern counts `{nr}` in it, receipts and business cards
    /// are read next to its file. Without a folder among the targets the PDF goes into it only
    /// when sending to Paperless-ngx fails.
    folder: PathBuf,
    /// Whether the main folder is a target (else Paperless-ngx only).
    into_folder: bool,
    /// The other folders, which get a copy under the same name.
    copies: Vec<PathBuf>,
    /// Whether Paperless-ngx is a target (PDFs only, see [`Target::sends`]).
    paperless: bool,
    name_pattern: String,
    format: Format,
    ocr: bool,
    /// PDF/A or a password, and the profile whose password (or token) it is (id and name).
    protection: PdfProtection,
    profile: String,
    profile_name: String,
    /// Paperless-ngx's address and what documents get there.
    paperless_url: String,
    paperless_correspondent: String,
    paperless_document_type: String,
    paperless_tags: Vec<String>,
    /// Whether a WebDAV server is a target; its address, the user and the folder there.
    webdav: bool,
    webdav_url: String,
    webdav_user: String,
    webdav_folder: String,
    /// The S3 storage, when it is a target.
    s3: Option<s3::Place>,
    /// How the pages split into documents (never for JPEG), and pages per document.
    split: Split,
    split_pages: u16,
    /// Read the document as a receipt into the receipts list, as a business card into a vCard.
    receipt_csv: bool,
    card_vcard: bool,
    /// How the pages are prepared, when a page scanned for the automatic profile is saved with
    /// this profile (see [`prep_of`]); `None`: as they are.
    prep: Option<lectoscan_doc::page::Options>,
    /// Write what the document says about itself into the PDF's metadata.
    metadata: bool,
    /// How the pages go into the PDF: file size and high compression.
    compression: lectoscan_doc::mrc::Compression,
    /// What a place does not take is kept for it (see [`Core::with_outbox`]).
    keep: bool,
}

impl Target {
    /// The scan values, which mirror the active profile.
    fn active(s: &Settings) -> Target {
        let base = s
            .active()
            .map_or_else(|| Target::of(&Profile::default()), Target::of);
        let format = s.format();
        Target {
            folder: s.folder.clone(),
            copies: base
                .copies
                .iter()
                .filter(|c| !same_folder(c, &s.folder))
                .cloned()
                .collect(),
            name_pattern: s.name_pattern.clone(),
            format,
            ocr: s.ocr,
            profile: s.profile.clone(),
            split: if format == Format::Pdf {
                base.split
            } else {
                Split::Off
            },
            ..base
        }
    }

    fn of(p: &Profile) -> Target {
        // a profile made in code may know only the mirror (`folder`, `destination`)
        let mut fixed = p.clone();
        fixed.fix_targets();
        let folders: Vec<PathBuf> = fixed
            .target_folders()
            .into_iter()
            .map(Path::to_path_buf)
            .collect();
        Target {
            folder: fixed.folder.clone(),
            into_folder: !folders.is_empty(),
            copies: folders.into_iter().skip(1).collect(),
            paperless: fixed.targets.contains(&SaveTarget::Paperless),
            name_pattern: p.name_pattern.clone(),
            format: p.format,
            ocr: p.ocr,
            protection: p.pdf_protection,
            profile: p.id.clone(),
            profile_name: p.name.clone(),
            paperless_url: p.paperless_url.clone(),
            paperless_correspondent: p.paperless_correspondent.clone(),
            paperless_document_type: p.paperless_document_type.clone(),
            paperless_tags: p.paperless_tags.clone(),
            webdav: fixed.sends_to_webdav(),
            webdav_url: p.webdav_url.clone(),
            webdav_user: p.webdav_user.clone(),
            webdav_folder: p.webdav_folder.clone(),
            s3: fixed.sends_to_s3().then(|| p.s3.clone()),
            split: p.splits(),
            split_pages: p.pages_per_part(),
            receipt_csv: p.receipt_csv,
            card_vcard: p.card_vcard,
            metadata: p.pdf_metadata,
            compression: p.compression(),
            keep: true,
            prep: None,
        }
    }

    /// [`Target::of`] for a document the automatic profile hands to `p`: its pages are prepared
    /// as `p` would have done.
    fn chosen(p: &Profile) -> Target {
        Target {
            prep: Some(prep_of(p, AUTOMATIC_DPI)),
            ..Target::of(p)
        }
    }

    /// Whether the files are PDFs with a password.
    fn locked(&self) -> bool {
        self.format == Format::Pdf && self.protection == PdfProtection::Password
    }

    /// Whether the PDF goes to Paperless-ngx (JPEGs always go into the folder).
    fn sends(&self) -> bool {
        self.format == Format::Pdf && self.paperless
    }

    /// Where the document went, for the list of recently saved documents.
    fn destination(&self) -> Destination {
        match (self.sends(), self.into_folder) {
            (false, _) => Destination::Folder,
            (true, false) => Destination::Paperless,
            (true, true) => Destination::Both,
        }
    }

    /// The folders a document is written into: `main` (the folder saving was given) when it is
    /// a target or nothing else takes the files, then the other folders, each once.
    fn folders(&self, main: &Path) -> Vec<PathBuf> {
        let mut out: Vec<PathBuf> = Vec::new();
        if self.into_folder || !(self.sends() || self.webdav || self.s3.is_some()) {
            out.push(main.to_path_buf());
        }
        for c in &self.copies {
            if !same_folder(c, main) && !out.iter().any(|o| same_folder(o, c)) {
                out.push(c.clone());
            }
        }
        out
    }

    /// Whether the saved document is read as a receipt or business card.
    fn extracts(&self) -> bool {
        self.receipt_csv || self.card_vcard
    }
}

/// Registers folders and e-mail addresses from the settings with the log, so none is ever written.
fn protect_settings(log: &Log, s: &Settings) {
    log.protect_path(&s.folder);
    for p in &s.profiles {
        log.protect_path(&p.folder);
        for address in p.email_to.split([',', ';']) {
            log.protect(diag::Secret::Email, address);
        }
        for t in p.targets.iter().chain(&p.last_targets) {
            if let Some(f) = t.path() {
                log.protect_path(f);
            }
        }
    }
    for f in s.recent_folders.iter().chain(&s.favorite_folders) {
        log.protect_path(f);
    }
}

/// A connection state for the log (English, with the message of a failure).
fn connection_log(c: &Connection) -> String {
    match c {
        Connection::Connected => "connected".to_owned(),
        Connection::ProfileMissing => {
            "connected, but Lectoscan has no profile on the panel".to_owned()
        }
        Connection::NotPaired => "not paired".to_owned(),
        Connection::NotSelected => "Lectoscan is not selected on the panel".to_owned(),
        Connection::Busy => "the scanner is busy with another program".to_owned(),
        Connection::NotFound if lectoscan_net::lan::denied() => {
            "no scanner found: macOS does not let Lectoscan reach the local network (no route \
             to host)"
                .to_owned()
        }
        Connection::NotFound => "no scanner found or it does not answer".to_owned(),
        Connection::Failed(m) => format!("failed: {m}"),
    }
}

/// Which profile is active, by place: names are the user's own and stay out of the log.
fn profile_place(s: &Settings) -> String {
    match s.profiles.iter().position(|p| p.id == s.profile) {
        Some(i) => format!("profile {} of {}", i + 1, s.profiles.len()),
        None => "no profile".to_owned(),
    }
}

/// How long the answer of [`Core::usb_rival`] counts: the window asks for it all the time.
const RIVAL_AGAIN: Duration = Duration::from_secs(3);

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
        let lang = settings.language.resolve();
        let fresh = settings.ensure_profiles(default_names(lang).each_ref().map(String::as_str));
        let automatic = settings.ensure_automatic(&i18n::text(lang, "profile.automatic"));
        if (fresh || automatic) && dirs.base.join("settings.json").is_file() {
            // an update from a version without profiles (or without the automatic profile):
            // keep the ids from now on
            let _ = settings.save(&dirs.base);
        }
        if let Ok(id) = Identity::load(dirs.identity())
            && panel::assign_ids(&mut settings.profiles, &id.prof_id)
        {
            // the panel IDs are given once and kept from now on
            let _ = settings.save(&dirs.base);
        }
        lectoscan_doc::ocr::set_languages(&settings.ocr_languages);
        let log = Arc::new(Log::new(dirs.logs()));
        log.protect_path(&dirs.base);
        protect_settings(&log, &settings);
        if let Ok(text) = std::fs::read_to_string(dirs.identity()) {
            log.protect_identity(&text);
        }
        Core {
            // a scanner set by hand is that one, whatever is plugged in
            usb: (usb::SUPPORTED && fixed.is_none())
                .then(|| Arc::new(usb::System) as Arc<dyn Port>),
            found: Mutex::default(),
            rivals: Box::new(crate::scansnap_home::rivals),
            rival_seen: Mutex::new(None),
            scanner_use: tokio::sync::RwLock::new(()),
            usb_model: Mutex::new(None),
            fixed,
            settings: Arc::new(Mutex::new(settings)),
            session: Arc::new(tokio::sync::Mutex::new(None)),
            identity_preview: Mutex::new(None),
            scanning: AtomicBool::new(false),
            pressed_early: AtomicBool::new(false),
            press_cancelled: AtomicBool::new(false),
            rest: None,
            paper: AtomicU8::new(0),
            paper_watch: Mutex::new(PaperWatch::new()),
            network_client: Mutex::new(NetworkClient::default()),
            profile_missing: AtomicBool::new(false),
            password_wanted: AtomicBool::new(false),
            old_panel_name: AtomicBool::new(false),
            pages: Mutex::new(BTreeMap::new()),
            next_id: AtomicU64::new(1),
            scans: AtomicU64::new(0),
            parts: Mutex::new((0, 0)),
            last_search: Mutex::new(None),
            scansnap_file: None,
            log,
            device: Mutex::new(None),
            model: Mutex::new(remembered_model(&dirs)),
            counters: Mutex::new(None),
            last_conn: Mutex::new(None),
            panel: Mutex::new(PanelState::default()),
            panel_delay: PANEL_DELAY,
            secrets: Arc::new(SystemStore::default()),
            paperless_timeout: paperless::UPLOAD_TIMEOUT,
            history: Arc::new(Mutex::new(History::load(&dirs.base))),
            raw_scans: None,
            has_glass: AtomicBool::new(false),
            on_glass: AtomicBool::new(false),
            one_side: AtomicBool::new(false),
            tells: Mutex::default(),
            network_search: None,
            other_asked: Mutex::new(None),
            rescue: None,
            rescue_scans: AtomicU64::new(0),
            outbox: None,
            text_models: None,
            pdf_text: Default::default(),
            fetching_models: AtomicBool::new(false),
            receipts_lock: Mutex::new(()),
            history_listener: Mutex::new(None),
            ocr_missing_told: AtomicBool::new(false),
            glass: Mutex::default(),
            dirs,
        }
    }

    /// Keeps the PDF passwords and Paperless-ngx tokens in `store` instead of the system's
    /// credential store (tests, the test build).
    pub fn with_secret_store(mut self, store: Arc<dyn SecretStore>) -> Core {
        self.secrets = store;
        self
    }

    /// Where the secrets are kept: the system's credential store, or the one given with
    /// [`with_secret_store`](Self::with_secret_store). The automation's API token and MQTT
    /// password live there too.
    pub fn secret_store(&self) -> Arc<dyn SecretStore> {
        self.secrets.clone()
    }

    /// Copies the secrets kept under the app's old name in `old` into this core's store, each
    /// only when it has none of its own (see [`legacy::copy_secrets`]); logs what it did.
    pub fn copy_old_secrets(&self, old: &dyn SecretStore) -> legacy::SecretsCopy {
        let ids: Vec<String> = self.settings().profiles.into_iter().map(|p| p.id).collect();
        let done = legacy::copy_secrets(old, self.secrets.as_ref(), &ids);
        if done.copied > 0 {
            self.log.info(format!(
                "{} secrets taken over from the old name Onyxscan",
                done.copied
            ));
        }
        for e in &done.failed {
            self.log
                .warn(format!("secret of the old name not taken over: {e}"));
        }
        done
    }

    /// Gives up uploads to Paperless-ngx after `d` instead of five minutes (tests).
    pub fn with_paperless_timeout(mut self, d: Duration) -> Core {
        self.paperless_timeout = d;
        self
    }

    /// Looks for a scanner at `port` before searching the network (tests).
    pub fn with_usb(mut self, port: Arc<dyn Port>) -> Core {
        self.usb = Some(port);
        self
    }

    /// Takes these programs for the ones that talk to a scanner on USB too (tests).
    pub fn with_rivals(mut self, rivals: impl Fn() -> Vec<String> + Send + Sync + 'static) -> Core {
        self.rivals = Box::new(rivals);
        self
    }

    /// The message for an error on USB. When the scanner does not answer, or not to what it was
    /// asked, and another program talks to it too, that comes first: the answers get mixed up.
    fn usb_error(&self, e: &Error) -> String {
        let error = net_error(e);
        if !matches!(e, Error::Timeout(_) | Error::Protocol(_)) {
            return error;
        }
        match self.rival_program().map(Self::rival_hint) {
            Some(hint) => format!("{hint} ({})", error.trim_end_matches('.')),
            None => error,
        }
    }

    fn rival_program(&self) -> Option<&'static str> {
        let file = (self.rivals)().into_iter().next()?;
        Some(crate::scansnap_home::rival_name(&file))
    }

    fn rival_hint(program: &str) -> String {
        tf("usb.rival", &[("program", program)])
    }

    /// The process list may have changed while quitting the other program.
    pub fn forget_usb_rival(&self) {
        *self.rival_seen.lock().unwrap_or_else(|p| p.into_inner()) = None;
    }

    /// What to say before a scan on USB when another program talks to the scanner too; `None`
    /// when nothing gets in the way. Looked up at most every few seconds.
    pub fn usb_rival(&self) -> Option<String> {
        self.usb_rival_info().map(|(_, hint)| hint)
    }

    /// Program and translated hint from the same observation.
    pub fn usb_rival_info(&self) -> Option<(&'static str, String)> {
        self.cached_rival()
            .map(|program| (program, Self::rival_hint(program)))
    }

    fn cached_rival(&self) -> Option<&'static str> {
        let mut last = self.rival_seen.lock().unwrap_or_else(|p| p.into_inner());
        if let Some((at, hint)) = &*last
            && at.elapsed() < RIVAL_AGAIN
        {
            return *hint;
        }
        let shared = self.usb.as_ref().is_some_and(|p| p.shared());
        let hint = (shared && self.sane().is_none() && self.usb_present())
            .then(|| self.rival_program())
            .flatten();
        *last = Some((Instant::now(), hint));
        hint
    }

    /// Whether a scanner is plugged in over USB that this system's app can use: it needs no
    /// setup. Only looks, does not connect.
    pub fn usb_present(&self) -> bool {
        let Some(port) = &self.usb else { return false };
        match self.use_scanner() {
            UseScanner::First => port.present(),
            UseScanner::Wifi(_) => false,
            UseScanner::Usb(name) => port.names().contains(&name.as_str()),
        }
    }

    fn use_scanner(&self) -> UseScanner {
        UseScanner::of(&self.settings().use_scanner)
    }

    /// The names of the scanners plugged in now, each once.
    pub fn usb_names(&self) -> Vec<&'static str> {
        let mut names = self.usb.as_ref().map(|p| p.names()).unwrap_or_default();
        names.sort_unstable();
        names.dedup();
        names
    }

    /// Uses another ScanSnap (see [`UseScanner`]); the next connect goes there. With `ip` the
    /// one at this address of the Wi-Fi, which the last [`search_all`](Self::search_all) found.
    pub async fn choose_scanner(&self, choice: &str, ip: Option<Ipv4Addr>) -> Result<(), String> {
        if self.is_scanning() {
            return Err(t("error.scan_running"));
        }
        let mut s = self.settings();
        s.use_scanner = match (UseScanner::of(choice), ip) {
            (UseScanner::First, _) => String::new(),
            // this one and no other, also when it gets another address
            (UseScanner::Wifi(_), Some(ip)) => {
                let found = self.found.lock().unwrap_or_else(|p| p.into_inner());
                let who = found.iter().find(|f| f.0 == ip).map(|f| f.1.clone());
                format!("wifi:{}", who.unwrap_or_else(|| ip.to_string()))
            }
            _ => choice.to_owned(),
        };
        // another maker's scanner would go first
        s.sane = None;
        self.set_settings(s)?;
        if let Some(ip) = ip.filter(|ip| self.scanner_ip() != Some(*ip)) {
            // another scanner may be another model
            self.forget_model();
            self.set_scanner_ip(ip)?;
        }
        self.forget_scanner().await;
        Ok(())
    }

    /// Whether this computer can go straight to scanning: it is paired, or its scanner needs no
    /// pairing (on USB, or another maker's).
    pub fn is_set_up(&self) -> bool {
        self.has_identity() || self.sane().is_some() || self.usb_present()
    }

    /// The scanner of another maker that is used, if one is chosen and this system can: in the
    /// network everywhere, through SANE on Linux.
    pub fn sane(&self) -> Option<SaneScanner> {
        self.settings()
            .sane
            .filter(|s| lectoscan_sane::SUPPORTED || s.network().is_some())
    }

    /// Uses this scanner of another maker from now on, or a ScanSnap again (`None`).
    pub async fn choose_sane(&self, choice: Option<SaneScanner>) -> Result<(), String> {
        if self.is_scanning() {
            return Err(t("error.scan_running"));
        }
        let mut s = self.settings();
        s.sane = choice;
        self.set_settings(s)?;
        self.forget_scanner().await;
        Ok(())
    }

    /// Reads sheets of this size from a scanner used through SANE.
    pub async fn set_sane_paper(&self, paper: SanePaper) -> Result<(), String> {
        let mut s = self.settings();
        s.sane_paper = paper;
        self.set_settings(s)?;
        if self.sane().is_some() && !self.is_scanning() {
            self.forget_scanner().await;
        }
        Ok(())
    }

    /// Finds network scanners with `f` instead of searching (tests).
    pub fn with_network_search(
        mut self,
        f: impl Fn() -> Vec<lectoscan_airscan::Found> + Send + Sync + 'static,
    ) -> Core {
        self.network_search = Some(Box::new(f));
        self
    }

    /// Whether the last scan was the page on a scanner's glass: whoever scanned it may lay on the
    /// next one, so it should wait for more instead of becoming a document of its own.
    pub fn on_glass(&self) -> bool {
        self.on_glass.load(Ordering::SeqCst)
    }

    /// Whether the backs of a stack need a scan of their own: the scanner's feeder reads one side
    /// only, and the last scan came from it (see [`pair_backs`](Self::pair_backs)).
    pub fn one_side(&self) -> bool {
        self.one_side.load(Ordering::SeqCst) && !self.on_glass()
    }

    /// Puts the `backs` of a stack, scanned after its `fronts` with the whole stack turned over,
    /// behind their fronts: they come in the opposite order. From then on both are one sheet.
    /// `None` when the numbers differ or pages are gone: nothing is changed then, a guess would
    /// mix up the document.
    pub fn pair_backs(&self, fronts: &[u64], backs: &[u64]) -> Option<Vec<u64>> {
        if fronts.is_empty() || fronts.len() != backs.len() {
            return None;
        }
        let mut map = self.pages.lock().unwrap_or_else(|p| p.into_inner());
        if !fronts.iter().chain(backs).all(|id| map.contains_key(id)) {
            return None;
        }
        let mut order = Vec::with_capacity(2 * fronts.len());
        for (front, back) in fronts.iter().zip(backs.iter().rev()) {
            let (sheet, part, name) = {
                let f = &map[front];
                (f.sheet, f.part, f.part_name.clone())
            };
            if let Some(b) = map.get_mut(back) {
                b.sheet = sheet;
                b.side = "back";
                b.part = part;
                b.part_name = name;
                // the document's date and sender are on its front
                b.doc = None;
            }
            order.extend([*front, *back]);
        }
        Some(order)
    }

    /// Lets go of the connection and of what the last scanner told about itself.
    async fn forget_scanner(&self) {
        self.shutdown().await;
        self.has_glass.store(false, Ordering::SeqCst);
        self.one_side.store(false, Ordering::SeqCst);
        self.on_glass.store(false, Ordering::SeqCst);
        *self.usb_model.lock().unwrap_or_else(|p| p.into_inner()) = None;
        *self.device.lock().unwrap_or_else(|p| p.into_inner()) = None;
        *self.counters.lock().unwrap_or_else(|p| p.into_inner()) = None;
        self.paper.store(0, Ordering::SeqCst);
    }

    /// Writes profile changes to the panel `d` after the last one instead of the usual three
    /// seconds (tests).
    pub fn with_panel_delay(mut self, d: Duration) -> Core {
        self.panel_delay = d;
        self
    }

    /// Text for finished PDFs.
    pub fn pdf_text(&self) -> &crate::pdf_text::PdfText {
        &self.pdf_text
    }

    /// The app's log (see [`crate::diag`]).
    pub fn log(&self) -> &Arc<Log> {
        &self.log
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
        if let Some(keys) = crate::hotkey::normalize(&s.scan_hotkey_keys) {
            s.scan_hotkey_keys = keys;
        }
        self.store_settings(s).map(|_| ())
    }

    /// Makes the setting "start at login" say what the system does (`on`), where the system's
    /// entry is the truth (macOS: the LaunchAgent, which the user may also remove in System
    /// Settings). Saves the settings only when that changes something; returns whether it did.
    pub fn sync_autostart(&self, on: bool) -> Result<bool, String> {
        let mut s = self.settings();
        if s.autostart == on {
            return Ok(false);
        }
        s.autostart = on;
        self.set_settings(s)?;
        Ok(true)
    }

    /// The identity's profile ID, if this PC is paired.
    fn identity_prof_id(&self) -> Option<String> {
        Identity::load(self.dirs.identity())
            .ok()
            .map(|id| id.prof_id)
    }

    /// Checks and stores `s`; returns it as stored. Panel IDs are the core's own: a profile
    /// without one keeps the one it has now, new profiles get one (see [`panel::assign_ids`]).
    /// When this changes what the panel should show, the panel is written soon (see
    /// [`sync_panel`](Self::sync_panel)).
    fn store_settings(&self, mut s: Settings) -> Result<Settings, String> {
        for p in &mut s.profiles {
            p.fix_automatic();
            p.fix_targets();
        }
        derive_uses(&mut s.profiles);
        check_settings(&s)?;
        let old = self.settings();
        for p in s.profiles.iter_mut().filter(|p| p.panel_id.is_empty()) {
            if let Some(q) = old.profiles.iter().find(|q| q.id == p.id) {
                p.panel_id = q.panel_id.clone();
            }
        }
        let ident = self.identity_prof_id();
        if let Some(ident) = &ident {
            panel::assign_ids(&mut s.profiles, ident);
        }
        protect_settings(&self.log, &s);
        s.save(&self.dirs.base)
            .map_err(|e| tf("error.settings_not_saved", &[("error", &e.to_string())]))?;
        lectoscan_doc::ocr::set_languages(&s.ocr_languages);
        self.apply_text_models(&s);
        *self.settings.lock().unwrap_or_else(|p| p.into_inner()) = s.clone();
        self.forget_secrets(&old, &s);
        if let Some(ident) = &ident
            && (panel::wanted(&old, ident) != panel::wanted(&s, ident)
                || old.scanner_folders != s.scanner_folders)
        {
            self.panel_state().changed = Some(Instant::now());
        }
        let raw = |s: &Settings| (s.raw_keep, s.raw_days, s.raw_limit_mb);
        if raw(&old) != raw(&s) {
            self.tidy_raw_scans();
        }
        Ok(s)
    }

    fn panel_state(&self) -> std::sync::MutexGuard<'_, PanelState> {
        self.panel.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn network_client(&self) -> std::sync::MutexGuard<'_, NetworkClient> {
        self.network_client
            .lock()
            .unwrap_or_else(|p| p.into_inner())
    }

    /// An AirScan device opened the scanner, started a scan or fetched pages: for a while paper
    /// put into the feeder is left to it (see [`poll`](Self::poll)).
    pub fn network_client_used(&self) {
        let now = Instant::now();
        let mut c = self.network_client();
        if !c.active(now) {
            self.log
                .info("AirScan: a device opened the scanner, paper put in now is left to it");
        }
        c.used(now);
    }

    /// An AirScan device asked for the scanner's status (see [`NetworkClient::asked`]).
    pub fn network_client_asked(&self) {
        self.network_client().asked(Instant::now());
    }

    /// Whether an AirScan device is using the scanner right now.
    pub fn network_client_active(&self) -> bool {
        self.network_client().active(Instant::now())
    }

    fn paper_watch(&self) -> std::sync::MutexGuard<'_, PaperWatch> {
        self.paper_watch.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Changes the settings with `f` and stores them; returns them.
    fn change(
        &self,
        f: impl FnOnce(&mut Settings) -> Result<(), String>,
    ) -> Result<Settings, String> {
        let mut s = self.settings();
        f(&mut s)?;
        self.store_settings(s)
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
    pub fn save_profile(&self, p: Profile) -> Result<Settings, String> {
        self.save_profile_with(p, None)
    }

    /// Like [`save_profile`](Self::save_profile), with a new PDF password for the profile
    /// (`None` or empty: keep the stored one). The password goes into the system's credential
    /// store, never into the settings. A profile that saves PDFs with a password needs one,
    /// given now or stored before; switched back to PDF/A its password is removed.
    pub fn save_profile_with(
        &self,
        p: Profile,
        password: Option<&str>,
    ) -> Result<Settings, String> {
        self.save_profile_secrets(p, password, None)
    }

    /// Like [`save_profile_with`](Self::save_profile_with), with a new Paperless-ngx API token
    /// as well (`None` or empty: keep the stored one). It goes into the system's credential
    /// store like the password. A profile that sends PDFs to Paperless-ngx needs a readable
    /// address and a token, given now or stored before; switched back to the folder only, its
    /// token is removed. Paperless-ngx cannot read PDFs with a password, so a profile does not
    /// send those.
    pub fn save_profile_secrets(
        &self,
        p: Profile,
        password: Option<&str>,
        token: Option<&str>,
    ) -> Result<Settings, String> {
        self.save_profile_all(
            p,
            &NewSecrets {
                password,
                token,
                ..NewSecrets::default()
            },
        )
    }

    /// Like [`save_profile_secrets`](Self::save_profile_secrets), with a new WebDAV password as
    /// well: a profile that uploads to a WebDAV server needs a readable address, a user name, a
    /// usable folder and a password, given now or stored before; one that uploads to S3 storage
    /// the same with a bucket and its keys.
    pub fn save_profile_all(
        &self,
        mut p: Profile,
        secrets: &NewSecrets<'_>,
    ) -> Result<Settings, String> {
        let NewSecrets {
            password,
            token,
            webdav_password,
            s3_secret,
        } = *secrets;
        p.name = p.name.trim().to_owned();
        if p.name.is_empty() {
            return Err(t("profiles.name_missing"));
        }
        p.fix_automatic();
        if !(1..=MAX_PANEL_ICON).contains(&p.panel_icon) {
            return Err(tf(
                "profiles.icon_range",
                &[("max", &MAX_PANEL_ICON.to_string())],
            ));
        }
        if p.name_pattern.trim().is_empty() {
            p.name_pattern = Settings::default().name_pattern;
        }
        if p.split == Split::Pages && !(1..=MAX_SPLIT_PAGES).contains(&p.split_pages) {
            return Err(tf(
                "profiles.split_pages_range",
                &[("max", &MAX_SPLIT_PAGES.to_string())],
            ));
        }
        // the editor sends the targets with their mirror; a caller that changed only the mirror
        // (`folder`, `destination`) changes the targets with it
        p.fix_targets();
        // The service preserves desktop-only settings it cannot edit. An old invalid
        // address must not block unrelated changes. Every draft checks it again.
        let current = self.settings();
        let old = current
            .profiles
            .iter()
            .find(|q| !p.id.is_empty() && q.id == p.id);
        if p.after_save == AfterSave::Email
            && !p.automatic
            && old.is_none_or(|q| q.email_to != p.email_to || q.after_save != p.after_save)
        {
            crate::after_save::recipients(&p.email_to)?;
        }
        if p.after_save == AfterSave::OpenWith && !p.automatic {
            crate::after_save::check_program(&p.open_with)?;
        }
        if old.is_none() {
            // the id the password is kept under must be the one the profile is stored with
            p.id = new_id();
            p.panel_id.clear();
        }
        p.paperless_url = p.paperless_url.trim().to_owned();
        p.paperless_correspondent = p.paperless_correspondent.trim().to_owned();
        p.paperless_document_type = p.paperless_document_type.trim().to_owned();
        p.paperless_tags = p
            .paperless_tags
            .iter()
            .map(|t| t.trim().to_owned())
            .filter(|t| !t.is_empty())
            .collect();
        let token = token.map(str::trim).filter(|t| !t.is_empty());
        if p.sends_to_paperless() {
            if p.pdf_protection == PdfProtection::Password {
                return Err(t("profiles.paperless_password"));
            }
            paperless::base_url(&p.paperless_url).map_err(|e| paperless::error_message(&e))?;
            if token.is_none() && !self.has_paperless_token(&p.id)? {
                return Err(t("profiles.paperless_token_missing"));
            }
        }
        p.webdav_url = p.webdav_url.trim().to_owned();
        p.webdav_user = p.webdav_user.trim().to_owned();
        let webdav_password = webdav_password.filter(|pw| !pw.is_empty());
        if p.sends_to_webdav() {
            let wrong = |e: webdav::Error| webdav::error_message(&e);
            webdav::base_url(&p.webdav_url).map_err(wrong)?;
            p.webdav_folder = webdav::folder_parts(&p.webdav_folder)
                .map_err(wrong)?
                .join("/");
            if p.webdav_user.is_empty() {
                return Err(wrong(webdav::Error::NoUser));
            }
            if webdav_password.is_none() && !self.has_webdav_password(&p.id)? {
                return Err(wrong(webdav::Error::NoPassword));
            }
        }
        let s3_secret = s3_secret.map(str::trim).filter(|s| !s.is_empty());
        if p.sends_to_s3() {
            p.s3 = p.s3.checked().map_err(|e| s3::error_message(&e))?;
            if s3_secret.is_none() && !self.has_s3_secret(&p.id)? {
                return Err(s3::error_message(&s3::Error::NoSecret));
            }
        }
        let password = password.filter(|pw| !pw.is_empty());
        if p.pdf_protection == PdfProtection::Password {
            match password {
                Some(pw) => self
                    .secrets
                    .set(Kind::PdfPassword, &p.id, pw)
                    .map_err(|e| tf("error.password_store", &[("error", &e)]))?,
                None if p.format == Format::Pdf && !self.has_pdf_password(&p.id)? => {
                    return Err(t("profiles.password_missing"));
                }
                None => {}
            }
        }
        if p.destination != Destination::Folder
            && let Some(token) = token
        {
            self.secrets
                .set(Kind::PaperlessToken, &p.id, token)
                .map_err(|e| tf("error.password_store", &[("error", &e)]))?;
        }
        if p.sends_to_webdav()
            && let Some(pw) = webdav_password
        {
            self.secrets
                .set(Kind::WebdavPassword, &p.id, pw)
                .map_err(|e| tf("error.password_store", &[("error", &e)]))?;
        }
        if p.sends_to_s3()
            && let Some(secret) = s3_secret
        {
            self.secrets
                .set(Kind::S3Secret, &p.id, secret)
                .map_err(|e| tf("error.password_store", &[("error", &e)]))?;
        }
        let id = p.id.clone();
        let done = self.change(|s| {
            match s.profiles.iter_mut().find(|q| q.id == p.id) {
                Some(q) => {
                    // the panel ID stays the profile's own, whatever the window sends, and so
                    // do the targets chosen last after a scan
                    p.panel_id = q.panel_id.clone();
                    p.last_targets = q.last_targets.clone();
                    *q = p.clone();
                }
                None => s.profiles.push(p.clone()),
            }
            if s.profile == p.id {
                s.select(&p.id);
            }
            Ok(())
        })?;
        self.unsent_profile(&id);
        Ok(done)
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
            if s.profiles.iter().all(|p| p.automatic) {
                // the automatic profile saves with the others: one of them stays
                return Err(t("profiles.last_normal"));
            }
            if s.active().is_none() {
                let first = s.profiles[0].id.clone();
                s.select(&first);
            }
            Ok(())
        })
    }

    /// Whether a PDF password is stored for the profile `id`.
    pub fn has_pdf_password(&self, id: &str) -> Result<bool, String> {
        self.has_secret(Kind::PdfPassword, id)
    }

    /// Whether a Paperless-ngx token is stored for the profile `id`.
    pub fn has_paperless_token(&self, id: &str) -> Result<bool, String> {
        self.has_secret(Kind::PaperlessToken, id)
    }

    /// Whether a WebDAV password is stored for the profile `id`.
    pub fn has_webdav_password(&self, id: &str) -> Result<bool, String> {
        self.has_secret(Kind::WebdavPassword, id)
    }

    /// Whether an S3 secret key is stored for the profile `id`.
    pub fn has_s3_secret(&self, id: &str) -> Result<bool, String> {
        self.has_secret(Kind::S3Secret, id)
    }

    fn has_secret(&self, kind: Kind, id: &str) -> Result<bool, String> {
        self.secrets
            .get(kind, id)
            .map(|p| p.is_some_and(|p| !p.is_empty()))
            .map_err(|e| tf("error.password_store", &[("error", &e)]))
    }

    /// Removes the stored secrets of profiles that had one in `old` and are gone in `new` or no
    /// longer use it: the password when saving PDF/A, the token when saving into the folder
    /// only. A failure is only logged: the entry stays unused.
    fn forget_secrets(&self, old: &Settings, new: &Settings) {
        let uses = |p: &Profile, kind: Kind| match kind {
            Kind::PdfPassword => p.pdf_protection == PdfProtection::Password,
            Kind::PaperlessToken => p.destination != Destination::Folder,
            Kind::WebdavPassword => p.sends_to_webdav(),
            Kind::S3Secret => p.sends_to_s3(),
            // not a profile's
            Kind::ApiToken
            | Kind::MqttPassword
            | Kind::PushToken
            | Kind::ScannerPassword
            | Kind::ScannerFolder => false,
        };
        for kind in [
            Kind::PdfPassword,
            Kind::PaperlessToken,
            Kind::WebdavPassword,
            Kind::S3Secret,
        ] {
            for p in old.profiles.iter().filter(|p| uses(p, kind)) {
                let kept = new.profiles.iter().any(|q| q.id == p.id && uses(q, kind));
                if !kept && let Err(e) = self.secrets.delete(kind, &p.id) {
                    self.log.warn(format!(
                        "removing a {} from the credential store: {e}",
                        match kind {
                            Kind::PdfPassword => "PDF password",
                            Kind::PaperlessToken => "Paperless-ngx token",
                            Kind::WebdavPassword => "WebDAV password",
                            Kind::S3Secret => "S3 secret key",
                            Kind::ApiToken => "API token",
                            Kind::MqttPassword => "MQTT password",
                            Kind::PushToken => "notification token",
                            Kind::ScannerPassword => "scanner password",
                            Kind::ScannerFolder => "network folder password",
                        }
                    ));
                }
            }
        }
    }

    /// Checks a Paperless-ngx address and token (`GET /api/`): `token`, or when it is `None` or
    /// empty the one stored for the profile `id`. Returns what to show, in the active language.
    pub async fn check_paperless(
        &self,
        url: &str,
        token: Option<&str>,
        id: &str,
    ) -> Result<String, String> {
        let token = match token.map(str::trim).filter(|t| !t.is_empty()) {
            Some(t) => Some(t.to_owned()),
            None => self.stored_secret(Kind::PaperlessToken, id).await?,
        };
        let Some(token) = token else {
            return Err(paperless::error_message(&paperless::Error::NoToken));
        };
        self.protect_paperless(url, &token);
        let result = match paperless::Server::new(url, &token, paperless::CHECK_TIMEOUT) {
            Ok(server) => server.check().await,
            Err(e) => Err(e),
        };
        match result {
            Ok(info) => {
                self.log.info("Paperless-ngx connection check: ok");
                Ok(match info.version {
                    Some(v) => tf("paperless.check_ok_version", &[("version", &v)]),
                    None => t("paperless.check_ok"),
                })
            }
            Err(e) => {
                self.log
                    .warn(format!("Paperless-ngx connection check failed: {e}"));
                Err(paperless::error_message(&e))
            }
        }
    }

    /// The secret of `kind` stored for the profile `id` (asking the store may block, hence off
    /// the async threads).
    async fn stored_secret(&self, kind: Kind, id: &str) -> Result<Option<String>, String> {
        let store = self.secrets.clone();
        let id = id.to_owned();
        tokio::task::spawn_blocking(move || store.get(kind, &id))
            .await
            .map_err(|e| tf("error.password_store", &[("error", &e.to_string())]))?
            .map(|t| t.filter(|t| !t.is_empty()))
            .map_err(|e| tf("error.password_store", &[("error", &e)]))
    }

    /// Keeps a token and Paperless-ngx's host out of the log, should either ever reach it.
    fn protect_paperless(&self, url: &str, token: &str) {
        self.log.protect(diag::Secret::Id, token);
        if let Some(host) = paperless::host(url) {
            self.log.protect(diag::Secret::Pc, &host);
        }
    }

    /// Checks a WebDAV address, user, folder and password: `password`, or when it is `None` or
    /// empty the one stored for the profile `id`. Returns what to show, in the active language.
    pub async fn check_webdav(
        &self,
        url: &str,
        user: &str,
        folder: &str,
        password: Option<&str>,
        id: &str,
    ) -> Result<String, String> {
        let password = match password.filter(|p| !p.is_empty()) {
            Some(p) => p.to_owned(),
            None => self
                .stored_secret(Kind::WebdavPassword, id)
                .await?
                .unwrap_or_default(),
        };
        self.protect_webdav(url, user, folder, &password);
        let result = async {
            let folder = webdav::folder_parts(folder)?;
            webdav::Server::new(url, user, &password, paperless::CHECK_TIMEOUT)?
                .check(&folder)
                .await
        }
        .await;
        match result {
            Ok(there) => {
                self.log.info("WebDAV connection check: ok");
                Ok(if there {
                    t("webdav.check_ok")
                } else {
                    t("webdav.check_ok_new")
                })
            }
            Err(e) => {
                self.log
                    .warn(format!("WebDAV connection check failed: {e}"));
                Err(webdav::error_message(&e))
            }
        }
    }

    /// Keeps a password, the user, the folder and the WebDAV server's host out of the log,
    /// should one ever reach it.
    fn protect_webdav(&self, url: &str, user: &str, folder: &str, password: &str) {
        self.log.protect(diag::Secret::Id, password);
        self.log.protect(diag::Secret::Id, user.trim());
        self.log.protect(diag::Secret::Id, folder.trim());
        if let Some(host) = webdav::host(url) {
            self.log.protect(diag::Secret::Pc, &host);
        }
    }

    /// Uploads `files` (name without extension, and data) to the WebDAV server of `target`;
    /// returns where they lie there. `again`: they were tried before.
    async fn send_to_webdav(
        &self,
        target: &Target,
        ext: &str,
        files: &[(&str, &[u8])],
        again: bool,
    ) -> Result<Vec<String>, webdav::Error> {
        let password = self
            .stored_secret(Kind::WebdavPassword, &target.profile)
            .await
            .map_err(webdav::Error::Other)?
            .ok_or(webdav::Error::NoPassword)?;
        self.protect_webdav(
            &target.webdav_url,
            &target.webdav_user,
            &target.webdav_folder,
            &password,
        );
        let folder = webdav::folder_parts(&target.webdav_folder)?;
        let server = webdav::Server::new(
            &target.webdav_url,
            &target.webdav_user,
            &password,
            self.paperless_timeout,
        )?;
        let mut done = Vec::with_capacity(files.len());
        for (name, data) in files {
            let place = if again {
                server.upload_again(&folder, name, ext, data, &done).await?
            } else {
                server.upload(&folder, name, ext, data).await?
            };
            done.push(place);
        }
        Ok(done)
    }

    /// Checks the S3 storage `place` with `secret`, or when it is `None` or empty the secret key
    /// stored for the profile `id`. Returns what to show, in the active language.
    pub async fn check_s3(
        &self,
        place: &s3::Place,
        secret: Option<&str>,
        id: &str,
    ) -> Result<String, String> {
        let secret = match secret.filter(|s| !s.is_empty()) {
            Some(s) => s.to_owned(),
            None => self
                .stored_secret(Kind::S3Secret, id)
                .await?
                .unwrap_or_default(),
        };
        self.protect_s3(place, &secret);
        let result = async {
            s3::Bucket::new(place, &secret, paperless::CHECK_TIMEOUT)?
                .check()
                .await
        }
        .await;
        match result {
            Ok(()) => {
                self.log.info("S3 connection check: ok");
                Ok(t("webdav.check_ok"))
            }
            Err(e) => {
                self.log.warn(format!("S3 connection check failed: {e}"));
                Err(s3::error_message(&e))
            }
        }
    }

    /// Keeps the keys, the bucket, the folder and the storage's host out of the log, should one
    /// ever reach it.
    fn protect_s3(&self, place: &s3::Place, secret: &str) {
        for s in [secret, &place.key_id, &place.bucket, &place.folder] {
            self.log.protect(diag::Secret::Id, s.trim());
        }
        if let Some(host) = webdav::host(&place.url) {
            self.log.protect(diag::Secret::Pc, &host);
        }
    }

    /// Uploads `files` (name without extension, and data) to the S3 storage `place` of
    /// `target`; returns where they lie in the bucket. `again`: they were tried before.
    async fn send_to_s3(
        &self,
        target: &Target,
        place: &s3::Place,
        ext: &str,
        files: &[(&str, &[u8])],
        again: bool,
    ) -> Result<Vec<String>, s3::Error> {
        let secret = self
            .stored_secret(Kind::S3Secret, &target.profile)
            .await
            .map_err(webdav::Error::Other)?
            .ok_or(s3::Error::NoSecret)?;
        self.protect_s3(place, &secret);
        let bucket = s3::Bucket::new(place, &secret, self.paperless_timeout)?;
        let mut done = Vec::with_capacity(files.len());
        for (name, data) in files {
            let key = if again {
                bucket.upload_again(name, ext, data, &done).await?
            } else {
                bucket.upload(name, ext, data).await?
            };
            done.push(key);
        }
        Ok(done)
    }

    /// Sends the PDF `pdf` named `name` (without `.pdf`) to the Paperless-ngx of `target`,
    /// titled with the name, created on `date` (the document's own date, when read). `again`: it
    /// was tried before; one that is there already counts as sent, without a task.
    async fn send_to_paperless(
        &self,
        target: &Target,
        name: &str,
        pdf: &[u8],
        date: Option<(i32, u8, u8)>,
        again: bool,
    ) -> Result<paperless::Sent, paperless::Error> {
        let token = self
            .stored_secret(Kind::PaperlessToken, &target.profile)
            .await
            .map_err(paperless::Error::Other)?
            .ok_or(paperless::Error::NoToken)?;
        self.protect_paperless(&target.paperless_url, &token);
        let server = paperless::Server::new(&target.paperless_url, &token, self.paperless_timeout)?;
        if again && server.has(name, pdf).await? {
            return Ok(paperless::Sent::default());
        }
        let file_name = format!("{name}.pdf");
        server
            .upload(&paperless::Upload {
                file_name: &file_name,
                title: name,
                pdf,
                correspondent: &target.paperless_correspondent,
                document_type: &target.paperless_document_type,
                tags: &target.paperless_tags,
                created: date,
            })
            .await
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
                p.panel_id.clear();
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
                // the automatic profile is Lectoscan's own: it stays, last
                let first = list[0].id.clone();
                let automatic: Vec<Profile> =
                    s.profiles.iter().filter(|p| p.automatic).cloned().collect();
                s.profiles = list;
                s.profiles.extend(automatic);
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

    /// Searches scanners on the local network with all three probes (about 2 s): supported
    /// ones first, then the others (other ScanSnap dialects, unknown replies). With a fixed
    /// endpoint (the test scanner) only that address is asked.
    pub async fn search_all(&self) -> Vec<lectoscan_net::Found> {
        let targets = match &self.fixed {
            Some(ep) => vec![std::net::SocketAddr::from((ep.ip, ep.discovery_port))],
            None => lectoscan_net::host::discovery_targets(
                Endpoint::scanner(Ipv4Addr::LOCALHOST).discovery_port,
            ),
        };
        let found = lectoscan_net::find_scanners(&targets, SEARCH_WAIT).await;
        let known = found.iter().filter_map(|f| Some((f.ip, who(f)?)));
        *self.found.lock().unwrap_or_else(|p| p.into_inner()) = known.collect();
        found
    }

    /// Searches scanners Lectoscan can connect to (`ssNR` ScanSnaps) on the local network.
    pub async fn search(&self) -> Vec<Ipv4Addr> {
        self.search_all()
            .await
            .into_iter()
            .filter(lectoscan_net::Found::supported)
            .map(|f| f.ip)
            .collect()
    }

    /// The scanners [`search`](Self::search) finds, or only the one that was chosen.
    async fn search_chosen(&self) -> Vec<Ipv4Addr> {
        let UseScanner::Wifi(Some(chosen)) = self.use_scanner() else {
            return self.search().await;
        };
        let all = self.search_all().await.into_iter();
        all.filter(|f| f.supported() && who(f).as_ref() == Some(&chosen))
            .map(|f| f.ip)
            .collect()
    }

    /// The address the user typed (`None`: search). Another one than before is another scanner:
    /// the one chosen no longer counts.
    pub fn set_address(&self, ip: Option<Ipv4Addr>) -> Result<(), String> {
        if ip == self.scanner_ip() {
            return Ok(());
        }
        let Some(ip) = ip else {
            self.clear_scanner_ip();
            return Ok(());
        };
        let mut s = self.settings();
        if matches!(UseScanner::of(&s.use_scanner), UseScanner::Wifi(Some(_))) {
            s.use_scanner = "wifi".into();
            self.set_settings(s)?;
        }
        self.set_scanner_ip(ip)
    }

    /// The address to use and whether it came from memory (then a failure may search again).
    async fn resolve(&self) -> Option<(Ipv4Addr, bool)> {
        if let Some(ep) = &self.fixed {
            return Some((ep.ip, false));
        }
        if let Some(ip) = self.scanner_ip() {
            return Some((ip, true));
        }
        self.search_chosen().await.first().map(|ip| (*ip, false))
    }

    /// Opens a session into `slot` unless one is open.
    ///
    /// A scanner on USB comes first. One whose Wi-Fi is on does not scan over USB: then it is
    /// used over Wi-Fi if this computer is paired. Its own message shows when neither works.
    async fn open_into(&self, slot: &mut Option<Link>) -> Connection {
        if slot.is_some() {
            return self.open_state();
        }
        if let Some(chosen) = self.sane() {
            return self.open_sane(slot, &chosen).await;
        }
        let usb = match self.use_scanner() {
            UseScanner::Wifi(_) => None,
            UseScanner::First => self.open_usb(slot, None).await,
            UseScanner::Usb(name) => {
                return match self.open_usb(slot, Some(name.clone())).await {
                    Some(Connection::Connected) => self.open_state(),
                    Some(c) => c,
                    None => Connection::Failed(tf("usb.not_plugged", &[("model", &name)])),
                };
            }
        };
        if usb == Some(Connection::Connected) {
            return self.open_state();
        }
        *self.usb_model.lock().unwrap_or_else(|p| p.into_inner()) = None;
        match (self.open_net(slot).await, usb) {
            (Connection::NotPaired | Connection::NotFound, Some(why)) => why,
            (c, _) => c,
        }
    }

    /// Opens the chosen scanner of another maker into `slot`.
    /// The network scanner `chosen`; one that is not where it was is looked for by its ID, which
    /// stays when its address changes.
    async fn open_airscan(
        &self,
        (address, id): (&str, &str),
        label: &str,
    ) -> Result<AirScanLink, Error> {
        let area = match self.settings().sane_paper {
            SanePaper::A4 => lectoscan_airscan::Area::A4,
            SanePaper::Letter => lectoscan_airscan::Area::LETTER,
            SanePaper::Legal => lectoscan_airscan::Area::LEGAL,
            SanePaper::Full => lectoscan_airscan::Area::FULL,
        };
        let e = match AirScanLink::open(address, label, area).await {
            Err(e @ Error::Unreachable(_)) if !id.is_empty() => e,
            r => return r,
        };
        let now = match &self.network_search {
            Some(f) => f(),
            None => network_scanners().await,
        };
        let Some(f) = now.iter().find(|f| f.uuid == id && f.address != address) else {
            return Err(e);
        };
        let link = AirScanLink::open(&f.address, label, area).await?;
        let mut s = self.settings();
        s.sane = Some(SaneScanner::in_network(&f.address, id, label));
        if let Err(e) = self.set_settings(s) {
            self.log
                .warn(format!("the scanner's new address was not saved: {e}"));
        }
        Ok(link)
    }

    async fn open_sane(&self, slot: &mut Option<Link>, chosen: &SaneScanner) -> Connection {
        let paper = match self.settings().sane_paper {
            SanePaper::A4 => lectoscan_sane::Paper::A4,
            SanePaper::Letter => lectoscan_sane::Paper::Letter,
            SanePaper::Legal => lectoscan_sane::Paper::Legal,
            SanePaper::Full => lectoscan_sane::Paper::Full,
        };
        let opened: Result<Box<dyn Other>, Error> = match chosen.network() {
            Some(n) => match self.open_airscan(n, &chosen.label).await {
                Ok(l) => Ok(Box::new(l)),
                Err(e) => Err(e),
            },
            None => match SaneLink::open(&chosen.name, &chosen.label, paper).await {
                Ok(l) => Ok(Box::new(l)),
                Err(e) => Err(e),
            },
        };
        // some give it the name of its owner or its room; the model's own name says nothing
        self.log.protect(diag::Secret::Id, &chosen.label);
        let link = match opened {
            Ok(l) => Link::Other(l),
            Err(e) => return Connection::Failed(sane_error(&e, &chosen.label)),
        };
        let way = match chosen.network() {
            Some(_) => "AirScan",
            None => "SANE",
        };
        let tells = link.tells();
        if tells.iter().any(|t| t.contains(&chosen.label)) || chosen.network().is_none() {
            self.log.allow(&chosen.label);
        }
        self.log
            .info(format!("connected through {way}: {}", chosen.label));
        *self.tells.lock().unwrap_or_else(|p| p.into_inner()) = tells;
        let a = link.abilities();
        self.has_glass.store(a.glass, Ordering::SeqCst);
        self.one_side
            .store(a.feeder && !a.both_sides, Ordering::SeqCst);
        *self.device.lock().unwrap_or_else(|p| p.into_inner()) = link.device().cloned();
        *self.usb_model.lock().unwrap_or_else(|p| p.into_inner()) = Some(link.model());
        self.profile_missing.store(false, Ordering::SeqCst);
        self.old_panel_name.store(false, Ordering::SeqCst);
        self.panel_state().seen = None;
        *self.counters.lock().unwrap_or_else(|p| p.into_inner()) = None;
        self.paper.store(0, Ordering::SeqCst);
        *slot = Some(link);
        Connection::Connected
    }

    /// Opens the scanner on USB (the one called `name`, if given) into `slot`; `None` without one,
    /// else how it went.
    async fn open_usb(&self, slot: &mut Option<Link>, name: Option<String>) -> Option<Connection> {
        let link = match UsbLink::open(self.usb.clone()?, name).await? {
            Ok((link, false)) => link,
            Ok((_, true)) => return Some(Connection::Failed(t("net.wifi_on"))),
            Err(Error::Unreachable(e)) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                return Some(Connection::Failed(t("usb.no_access")));
            }
            Err(Error::Unreachable(e)) if e.kind() == std::io::ErrorKind::ResourceBusy => {
                return Some(Connection::Busy);
            }
            Err(e) => return Some(Connection::Failed(self.usb_error(&e))),
        };
        let mut link = Link::Usb(Box::new(link));
        let model = link.model();
        if let Some(d) = link.device() {
            self.log.info(format!(
                "connected over USB: {} {}, firmware {}",
                d.vendor, d.product, d.revision
            ));
            let rivals = (self.rivals)();
            if !rivals.is_empty() {
                // the answers to its commands and ours would mix
                self.log.warn(format!(
                    "another program that uses the scanner is running: {}",
                    rivals.join(", ")
                ));
            }
            *self.device.lock().unwrap_or_else(|p| p.into_inner()) = Some(d.clone());
        }
        if !model.tested {
            self.log.info(format!(
                "{} over USB is new and not tested on a real device yet",
                model.name
            ));
        }
        for w in link.take_warnings() {
            self.log.warn(w);
        }
        *self.usb_model.lock().unwrap_or_else(|p| p.into_inner()) = Some(model);
        // no users, profiles or counters over USB
        self.profile_missing.store(false, Ordering::SeqCst);
        self.old_panel_name.store(false, Ordering::SeqCst);
        self.panel_state().seen = None;
        *self.counters.lock().unwrap_or_else(|p| p.into_inner()) = None;
        *slot = Some(link);
        Some(Connection::Connected)
    }

    /// Opens a session over the network into `slot`.
    async fn open_net(&self, slot: &mut Option<Link>) -> Connection {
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
        if from_memory && !self.reachable(ip).await {
            let now = Instant::now();
            if !search_due(
                *self.last_search.lock().unwrap_or_else(|p| p.into_inner()),
                now,
            ) {
                return Connection::NotFound;
            }
            *self.last_search.lock().unwrap_or_else(|p| p.into_inner()) = Some(now);
            let Some(new_ip) = self.search_chosen().await.into_iter().find(|f| *f != ip) else {
                return Connection::NotFound;
            };
            return match self.open_session(self.endpoint(new_ip), &id).await {
                Ok(s) => self.opened(slot, s, new_ip, &id).await,
                Err(e) => connection_of(&e),
            };
        }
        let opened = match self.open_session(self.endpoint(ip), &id).await {
            Err(Error::Unreachable(_) | Error::Timeout(_)) if from_memory => {
                // The remembered address may be stale: search once.
                match self.search_chosen().await.into_iter().find(|f| *f != ip) {
                    Some(new_ip) => self
                        .open_session(self.endpoint(new_ip), &id)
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

    /// Whether the scanner at `ip` takes connections: on its control port (iX1500, iX1600) or on
    /// its HTTPS port (iX2500, which refuses the control port); the model seen last decides which,
    /// both are tried while it is not known.
    async fn reachable(&self, ip: Ipv4Addr) -> bool {
        let ep = self.endpoint(ip);
        let api = self.net_model().map(|m| m.api);
        (api != Some(Api::Https) && lectoscan_net::reachable(ip, ep.control_port, PROBE_WAIT).await)
            || (matches!(api, None | Some(Api::Https))
                && lectoscan_net::reachable(ip, ep.https_port, PROBE_WAIT).await)
    }

    /// The iX2500 scanners this computer knows (pinned key, approval).
    fn trust(&self) -> Trust {
        Trust::file(self.dirs.ix2500())
    }

    /// Opens a session, naming the model seen last: a scanner that just ended a session does not
    /// answer discovery for a while.
    async fn open_session(&self, ep: Endpoint, id: &Identity) -> Result<Session, Error> {
        // the password entered for an iX500 is read from the credential store only when it is
        // needed: when the model seen last is one, or when the factory password was refused
        let vens = self.net_model().is_some_and(|m| m.api == Api::VensOld);
        let access = self.vens_access(if vens { self.scanner_password() } else { None });
        let mut opened =
            Session::open_full(ep, id.clone(), self.net_model(), &self.trust(), &access).await;
        if !vens
            && matches!(opened, Err(Error::Password { entered: false }))
            && let Some(pw) = self.scanner_password()
        {
            let access = self.vens_access(Some(pw));
            opened =
                Session::open_full(ep, id.clone(), self.net_model(), &self.trust(), &access).await;
        }
        if let Err(Error::Password { .. }) = &opened {
            self.password_wanted.store(true, Ordering::SeqCst);
        }
        if let Err(Error::NotPaired | Error::CertificateChanged { .. }) = &opened {
            // only an iX2500 answers so: remember the model for the setup and the Scanner card
            self.remember_model(&lectoscan_proto::model::IX2500);
        }
        if let Err(Error::NoHostId) = &opened {
            // only an iX1300 answers so
            self.remember_model(&lectoscan_proto::model::IX1300);
        }
        if let Err(Error::CertificateChanged { pinned, presented }) = &opened {
            self.log.error(format!(
                "the scanner's certificate changed since pairing (pinned key {pinned}, now {presented}); nothing sent"
            ));
        }
        opened
    }

    /// What a session with an iX500, iX100 or iX110 needs: the kept host IDs and `password`.
    fn vens_access(&self, password: Option<String>) -> lectoscan_net::ix500::Access {
        lectoscan_net::ix500::Access::file(self.dirs.ix500()).with_password(password)
    }

    /// The Wi-Fi password the user entered for the scanner, if any; a store that cannot be
    /// read counts as none (the factory password is tried) and is logged.
    fn scanner_password(&self) -> Option<String> {
        match self
            .secrets
            .get(Kind::ScannerPassword, crate::secrets::SCANNER)
        {
            Ok(p) => p.filter(|p| !p.is_empty()),
            Err(e) => {
                self.log.warn(format!(
                    "scanner password not read from the credential store: {e}"
                ));
                None
            }
        }
    }

    /// Keeps the Wi-Fi password of an iX500, iX100 or iX110 in the credential store for the
    /// next pairing and every session; empty removes it (the factory password is used again).
    pub fn set_scanner_password(&self, password: &str) -> Result<(), String> {
        let store =
            |r: Result<(), String>| r.map_err(|e| tf("error.password_store", &[("error", &e)]));
        if password.is_empty() {
            store(
                self.secrets
                    .delete(Kind::ScannerPassword, crate::secrets::SCANNER),
            )?;
        } else {
            lectoscan_proto::ix500::encode_password(password)
                .map_err(|_| t("setup.password_invalid"))?;
            store(
                self.secrets
                    .set(Kind::ScannerPassword, crate::secrets::SCANNER, password),
            )?;
        }
        self.password_wanted.store(false, Ordering::SeqCst);
        self.log.info(if password.is_empty() {
            "scanner password removed: the factory password is used"
        } else {
            "scanner password stored in the credential store"
        });
        Ok(())
    }

    /// Whether the scanner (an iX500, iX100 or iX110) refused its Wi-Fi password at the last
    /// try: the setup then asks for it.
    pub fn scanner_password_wanted(&self) -> bool {
        self.password_wanted.load(Ordering::SeqCst)
    }

    /// Keeps the model in memory and in `model.json`, so the next start knows it before the
    /// scanner answered: its search, its password and its setup text follow it at once.
    fn remember_model(&self, m: &'static Model) {
        let before = self
            .model
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .replace(m);
        if before != Some(m) {
            let _ = std::fs::create_dir_all(&self.dirs.base);
            let _ = std::fs::write(
                self.dirs.model(),
                format!("{}\n", serde_json::json!({ "model": m.short })),
            );
        }
    }

    fn forget_model(&self) {
        *self.model.lock().unwrap_or_else(|p| p.into_inner()) = None;
        let _ = std::fs::remove_file(self.dirs.model());
    }

    /// Keeps a freshly opened session and its address, checks the panel profile.
    async fn opened(
        &self,
        slot: &mut Option<Link>,
        s: Session,
        ip: Ipv4Addr,
        id: &Identity,
    ) -> Connection {
        if self.fixed.is_none() {
            let _ = self.set_scanner_ip(ip);
        }
        if let Some(d) = s.device() {
            self.log.info(format!(
                "session opened: {} {}, firmware {}",
                d.vendor, d.product, d.revision
            ));
            *self.device.lock().unwrap_or_else(|p| p.into_inner()) = Some(d.clone());
        } else {
            self.log.info("session opened (the scanner named no model)");
        }
        if let Some(fields) = s.unnamed_firmware() {
            self.log.info(format!(
                "no firmware version in the scanner's answer: {fields}"
            ));
        }
        let model = s.model();
        if !model.tested {
            self.log.info(format!(
                "{} support is new and not tested on a real device yet",
                model.name
            ));
        }
        if model.api == Api::Https {
            self.log
                .info("scan button: the scanner's hardware status is polled (iX2500)");
        }
        if let Some(note) = s.registration_note() {
            self.log.info(format!("{}: {note}", model.name));
            self.password_wanted.store(false, Ordering::SeqCst);
        }
        if model.button == lectoscan_proto::model::ButtonSignal::Udp {
            self.log.info(if s.listens_for_button() {
                "scan button: listening for the scanner's notices (UDP)"
            } else {
                "scan button: the notice port is taken (ScanSnap Home?); only the status tells"
            });
        }
        self.remember_model(model);
        let mut s = Link::Net(s);
        self.read_counters(&mut s).await;
        *slot = Some(s);
        if model.api != Api::Ssnr {
            // the iX2500 has no user list: its panel lists this computer by the profile pairing
            // installed (profiles per profile of the app are not supported there yet); the
            // iX1300, iX500, iX100 and iX110 have neither a panel nor users
            self.profile_missing.store(false, Ordering::SeqCst);
            self.old_panel_name.store(false, Ordering::SeqCst);
            self.panel_state().seen = None;
            return self.open_state();
        }
        let list = read_list(self.endpoint(ip), id).await;
        let missing = list
            .as_ref()
            .is_some_and(|l| selected_without_profile(l, &id.host_id_hex()));
        self.profile_missing.store(missing, Ordering::SeqCst);
        if let Some(l) = &list {
            let old = lectoscan_proto::users::shows_old_name(l, &id.host_id_hex());
            self.old_panel_name.store(old, Ordering::SeqCst);
        }
        // compared with the profiles by the next sync_panel
        self.panel_state().seen = list;
        self.open_state()
    }

    /// Reads the page counters and keeps them; logs the total when it changed. A failed read is
    /// logged and changes nothing else (the values read before stay).
    async fn read_counters(&self, s: &mut Link) {
        if !s.model().counters {
            return; // not known how this model tells them
        }
        match s.read_counters().await {
            Ok(c) => {
                let before = self
                    .counters
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .replace(c);
                if before.map(|b| b.total) != Some(c.total) {
                    self.log.info(format!("counters: total {}", c.total));
                }
            }
            Err(e) => self.log.warn(format!("counters not read: {e}")),
        }
    }

    /// The model profile of the scanner, once a session opened (also after it closed).
    pub fn model(&self) -> Option<&'static Model> {
        let usb = *self.usb_model.lock().unwrap_or_else(|p| p.into_inner());
        usb.or_else(|| self.net_model())
    }

    /// The model last used over the network, whatever is on USB.
    fn net_model(&self) -> Option<&'static Model> {
        *self.model.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// The connection state in the active language; "connected" names the model once known.
    pub fn connection_text(&self, c: &Connection) -> String {
        match (c, self.model()) {
            (Connection::Connected, Some(m)) if m.api == Api::Usb => {
                tf("status.connected_usb", &[("model", m.name)])
            }
            (Connection::Connected, Some(m)) => tf("status.connected_model", &[("model", m.name)]),
            _ => connection_message(c),
        }
    }

    /// Model and firmware of the scanner, once a session told them (also after it closed).
    pub fn device(&self) -> Option<Inquiry> {
        self.device
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    /// The scanner's page counters as last read: when a session opened and after each scan.
    pub fn counters(&self) -> Option<Counters> {
        *self.counters.lock().unwrap_or_else(|p| p.into_inner())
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
        let c = self.open_into(&mut slot).await;
        self.note_connection(&c);
        c
    }

    /// Logs a connection state when it differs from the one seen last.
    fn note_connection(&self, c: &Connection) {
        let mut last = self.last_conn.lock().unwrap_or_else(|p| p.into_inner());
        if last.as_ref() == Some(c) {
            return;
        }
        *last = Some(c.clone());
        drop(last);
        let line = format!("connection: {}", connection_log(c));
        match c {
            Connection::Connected => self.log.info(line),
            _ => self.log.warn(line),
        }
    }

    /// The connection state seen last (`None` before the first try).
    pub fn last_connection(&self) -> Option<Connection> {
        self.last_conn
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    /// One status poll: `Ok(true)` if the panel's Scan button was pressed. Returns `Ok(false)`
    /// while a scan runs or someone else uses the session; an error drops the session so the
    /// next [`connect`](Self::connect) opens a fresh one. See [`poll`](Self::poll), which also
    /// tells when paper put into the feeder is to start a scan.
    pub async fn button_pressed(&self) -> Result<bool, String> {
        Ok(self.poll().await? == Poll::Button)
    }

    /// How long to wait between two [`poll`](Self::poll)s.
    pub fn poll_pause(&self) -> Duration {
        match self.model() {
            Some(m) if m.api == Api::Usb => usb::POLL,
            _ => lectoscan_net::DEFAULT_POLL,
        }
    }

    /// One status poll, as [`button_pressed`](Self::button_pressed): [`Poll::Button`] when the
    /// panel's Scan button was pressed, [`Poll::Paper`] when paper put into the feeder rested
    /// for the settle time and a profile scans as soon as paper is in (see
    /// [`feeder::PaperWatch`]; once per insertion). Then [`paper_profile`](Self::paper_profile)
    /// tells whether the profile chosen now is one of them. Paper put in while an AirScan
    /// device uses the scanner is left to that device.
    pub async fn poll(&self) -> Result<Poll, String> {
        if self.scanning.load(Ordering::SeqCst) {
            return Ok(Poll::Idle);
        }
        let Ok(mut slot) = self.session.try_lock() else {
            return Ok(Poll::Idle);
        };
        let Some(s) = slot.as_mut() else {
            return Err(t("error.not_connected"));
        };
        if !s.abilities().worth_asking() {
            // no button and no word about paper; asking would take it from others
            return Ok(Poll::Idle);
        }
        if self.resting(s) {
            return Ok(Poll::Idle);
        }
        let settings = self.settings();
        if s.is_other() {
            // a printer has more to do than to answer, and sleeps when it is left alone
            let wanted = settings.profiles.iter().any(|p| p.scan_on_paper)
                || settings.automation.api
                || settings.automation.mqtt;
            let mut asked = self.other_asked.lock().unwrap_or_else(|p| p.into_inner());
            if !wanted || asked.is_some_and(|t| t.elapsed() < OTHER_PAUSE) {
                return Ok(Poll::Idle);
            }
            *asked = Some(Instant::now());
        }
        let mut look = s.look().await;
        if self.press_cancelled.swap(false, Ordering::SeqCst)
            && let Ok((_, pressed @ true)) = &mut look
        {
            // a scan that is stopped before its first sheet answers the press
            self.log
                .info("the press of the Scan button belongs to the cancelled scan");
            let stop = Stop::default();
            stop.ask();
            let _ = s
                .scan_until(ScanSettings::DEFAULT, Trigger::Button, &stop, |_| {})
                .await;
            *pressed = false;
        }
        match look {
            Ok((loaded, pressed)) => {
                let now = if loaded { 2 } else { 1 };
                let before = self.paper.swap(now, Ordering::SeqCst);
                self.note_use(
                    before != now,
                    pressed,
                    settings.profiles.iter().any(|p| p.scan_on_paper)
                        || settings.automation.api
                        || settings.automation.mqtt,
                );
                let start = self.paper_watch().seen(
                    loaded,
                    Instant::now(),
                    feeder::paper_settle(&settings),
                );
                let early = self.pressed_early.swap(false, Ordering::SeqCst);
                if early {
                    self.log.info(if loaded {
                        "the Scan button was pressed during the last scan: scanning the next stack"
                    } else {
                        "the Scan button was pressed during the last scan, but no paper is in"
                    });
                }
                Ok(if pressed || s.take_button_press() || early && loaded {
                    Poll::Button
                } else if start && settings.profiles.iter().any(|p| p.scan_on_paper) {
                    if self.network_client_active() {
                        self.log.info(
                            "paper in the feeder, not scanning: an AirScan device is using the \
                             scanner",
                        );
                        Poll::Idle
                    } else {
                        Poll::Paper
                    }
                } else {
                    Poll::Idle
                })
            }
            Err(e) => {
                let usb = slot.as_ref().is_some_and(Link::is_usb);
                *slot = None;
                self.log
                    .warn(format!("status poll failed, connecting again: {e}"));
                Err(if usb {
                    self.usb_error(&e)
                } else {
                    net_error(&e)
                })
            }
        }
    }

    /// Leaves an iX1600 alone while nobody uses it: every status poll switches its display on again.
    /// It tells by itself when somebody presses Scan. Not for a program that has to know at once
    /// whether paper is in.
    pub fn with_rest(self) -> Core {
        self.with_rest_after(REST_AFTER)
    }

    /// [`with_rest`](Self::with_rest) after another time than two minutes.
    pub fn with_rest_after(mut self, after: Duration) -> Core {
        self.rest = Some(Mutex::new(Rest {
            used: Instant::now(),
            quiet: false,
            heard: self.dirs.heard().is_file(),
            told: None,
            unheard: None,
            answers: false,
            after,
            silence: REST_SILENCE,
        }));
        self
    }

    /// [`with_rest_after`](Self::with_rest_after) with another time than 30 s without an answer.
    pub fn with_rest_silence(self, silence: Duration) -> Core {
        if let Some(rest) = &self.rest {
            rest.lock().unwrap_or_else(|p| p.into_inner()).silence = silence;
        }
        self
    }

    /// Somebody uses the app: the scanner is asked again right away.
    pub fn wake(&self) {
        if let Some(rest) = &self.rest {
            let mut r = rest.lock().unwrap_or_else(|p| p.into_inner());
            r.used = Instant::now();
            r.quiet = false;
        }
    }

    /// Whether to leave `s` alone now.
    fn resting(&self, s: &Link) -> bool {
        let (Some(rest), Some(told)) = (&self.rest, s.take_notices()) else {
            return false;
        };
        let mut r = rest.lock().unwrap_or_else(|p| p.into_inner());
        if !told.is_empty() {
            self.log.info(format!(
                "the scanner tells by itself: {}{}",
                told.iter()
                    .map(|c| format!("{c:02x}"))
                    .collect::<Vec<_>>()
                    .join(" "),
                if r.quiet { ", it is used again" } else { "" }
            ));
            r.used = Instant::now();
            r.quiet = false;
            r.told = Some(r.used);
            r.unheard = None;
            if !r.heard {
                r.heard = true;
                let _ = std::fs::write(self.dirs.heard(), "");
            }
        } else if r.unheard.is_some_and(|t| t.elapsed() > REST_TOLD) {
            // a firewall since then: only asking tells of the next press
            r.unheard = None;
            r.heard = false;
            let _ = std::fs::remove_file(self.dirs.heard());
            self.log
                .warn("the scanner's messages do not arrive: it is asked all the time again");
        }
        let silent = s.silent_for() > r.silence;
        if !r.quiet {
            // seen on a real one: it works, but answers no keep-alive
            r.answers = !silent;
        } else if r.answers && silent {
            self.log.info("the scanner no longer answers, looking");
            r.quiet = false;
            r.used = Instant::now();
        }
        s.rest(r.quiet);
        r.quiet
    }

    /// Notes what a status poll saw: the scanner is `used`, or for a while it was not.
    fn note_use(&self, used: bool, pressed: bool, watches_paper: bool) {
        let Some(rest) = &self.rest else { return };
        let mut r = rest.lock().unwrap_or_else(|p| p.into_inner());
        if pressed && r.heard && r.told.is_none_or(|t| t.elapsed() > REST_TOLD) {
            r.unheard.get_or_insert_with(Instant::now);
        }
        if used || pressed || watches_paper {
            r.used = Instant::now();
        } else if r.heard && !r.quiet && r.used.elapsed() > r.after {
            r.quiet = true;
            self.log
                .info("the scanner is not used: it is left alone until it tells by itself");
        }
    }

    /// Waits for `work` (pages prepared or saved) and looks at the Scan button of a scanner on
    /// USB meanwhile: it tells of a press only as long as it is held. Over the network a press
    /// waits for the next [`poll`](Self::poll).
    pub async fn while_watching<T>(&self, work: impl Future<Output = T>) -> T {
        let mut work = std::pin::pin!(work);
        loop {
            tokio::select! {
                done = &mut work => return done,
                () = tokio::time::sleep(self.poll_pause()) => {}
            }
            // never cut short: a dropped look would lose the connection
            let Ok(mut slot) = self.session.try_lock() else {
                continue;
            };
            if let Some(s) = slot.as_mut().filter(|s| s.is_usb())
                && let Ok(st) = s.status().await
                && st.button_requested()
            {
                self.pressed_early.store(true, Ordering::SeqCst);
            }
        }
    }

    /// Scans everything in the feeder with the current settings. Pages that arrived are kept,
    /// also when the scan stops early. A second scan while one runs is refused.
    pub async fn scan(&self, trigger: Trigger) -> ScanResult {
        self.scan_with(trigger, |_| {}).await
    }

    /// Like [`scan`](Self::scan), telling `progress` how far it is: [`ScanProgress::Scanning`]
    /// once the scanner is reached, then, after the last sheet, [`ScanProgress::Preparing`]
    /// with every page that is ready (pages are cut, checked and turned while the scanner still
    /// feeds; what is left is counted from there). Called from other threads too.
    pub async fn scan_with(
        &self,
        trigger: Trigger,
        progress: impl Fn(ScanProgress) + Send + Sync + 'static,
    ) -> ScanResult {
        self.scan_in(Start::from(trigger), progress, None, &Stop::default())
            .await
    }

    /// Scans everything in the feeder until the person asks for `stop`, which belongs to this scan
    /// only: asked early it counts from the start, asked late it does nothing. The sheet being
    /// read is finished and the pages so far are kept (see [`ScanResult::cancelled`]); a scanner
    /// that delivers no more is waited for some seconds only, and is told to let go of the scan
    /// afterwards. `None` when there is no such profile.
    pub async fn scan_until(
        &self,
        by: ScanBy,
        stop: &Stop,
        progress: impl Fn(ScanProgress) + Send + Sync + 'static,
    ) -> Option<ScanResult> {
        let (start, values) = match by {
            ScanBy::Pc => (Start::Pc, None),
            ScanBy::Button => (Start::Button, None),
            ScanBy::Paper => (Start::Paper, None),
            ScanBy::Profile(id) => {
                let mut s = self.settings();
                if !s.select(&id) {
                    return None;
                }
                (Start::Pc, Some(s))
            }
        };
        Some(self.scan_in(start, progress, values, stop).await)
    }

    /// Scans everything in the feeder from the PC with `values` instead of the settings' scan
    /// values and profiles (an eSCL/AirScan client's request); the pages are prepared as usual
    /// (cut, turned, cleaned) and held like any scan's, see [`ScanValues`].
    pub async fn scan_values(&self, values: ScanValues) -> ScanResult {
        let s = values.settings(&self.settings());
        let stop = Stop::with_sheet_wait(NETWORK_SHEET_WAIT);
        self.scan_in(Start::Pc, |_| {}, Some(s), &stop).await
    }

    /// Scans everything in the feeder from the PC with the profile `id` instead of the active
    /// one (a script or Home Assistant asked for it): its scan values, processing and splitting.
    /// The active profile stays as it is. `None` when there is no such profile.
    pub async fn scan_profile(
        &self,
        id: &str,
        progress: impl Fn(ScanProgress) + Send + Sync + 'static,
    ) -> Option<ScanResult> {
        let by = ScanBy::Profile(id.to_owned());
        self.scan_until(by, &Stop::default(), progress).await
    }

    /// The profile that paper put into the feeder scans with (see [`poll`](Self::poll)): the
    /// active one. `None` when it does not scan as soon as paper is in.
    ///
    /// The panel is not asked: it names its choice only when Scan is pressed there (0x0200, see
    /// `docs/protocol/ix1600-notes.md`), and that press makes the panel's profile the active
    /// one anyway. So the profile is the one of the last Scan press on the panel, or the one
    /// chosen in the app since.
    pub fn paper_profile(&self) -> Option<Profile> {
        let s = self.settings();
        let p = s.active()?;
        if !p.scan_on_paper {
            self.log.info(format!(
                "paper in the feeder: the active profile ({}) does not scan on its own",
                profile_place(&s)
            ));
            return None;
        }
        Some(p.clone())
    }

    /// Scans everything in the feeder from the PC with the active profile: paper was put into
    /// the feeder (see [`paper_profile`](Self::paper_profile)).
    pub async fn scan_paper(
        &self,
        progress: impl Fn(ScanProgress) + Send + Sync + 'static,
    ) -> ScanResult {
        self.scan_in(Start::Paper, progress, None, &Stop::default())
            .await
    }

    /// Reserve the scanner until reconnecting finishes. A simultaneous click does nothing.
    pub fn try_scanner_repair(&self) -> Option<impl Drop + '_> {
        self.scanner_use.try_write().ok()
    }

    /// Whether a scan runs right now (from the PC, the button or an eSCL client).
    pub fn is_scanning(&self) -> bool {
        self.scanning.load(Ordering::SeqCst)
    }

    /// Whether paper is in the feeder, as the last status poll said (`None` before the first, and
    /// while the scanner is left alone, see [`with_rest`](Self::with_rest)).
    /// A scanner with a glass can scan without: then only paper is said, never "no paper".
    pub fn paper_loaded(&self) -> Option<bool> {
        let rest = self.rest.as_ref();
        if rest.is_some_and(|r| r.lock().unwrap_or_else(|p| p.into_inner()).quiet) {
            return None;
        }
        match self.paper.load(Ordering::SeqCst) {
            1 if self.has_glass.load(Ordering::SeqCst) => None,
            1 => Some(false),
            2 => Some(true),
            _ => None,
        }
    }

    /// The person cancelled a scan before the scanner was told of it.
    fn cancelled_early(&self, start: Start) -> ScanResult {
        self.log.info(CANCELLED_EARLY);
        // the paper is still in: it does not start the next scan by itself
        self.paper_watch().scan_ended(false);
        if matches!(start, Start::Button) {
            self.press_cancelled.store(true, Ordering::SeqCst);
        }
        ScanResult {
            cancelled: true,
            ..ScanResult::nothing(None, self.settings().profile)
        }
    }

    /// Tells the scanner of a cancelled scan nobody waits for any more to let go of it, behind the
    /// person's back. Until that is done the connection is in use: no status poll gets in
    /// between, and the next scan waits for it.
    fn release_behind(&self, mut slot: Slot) {
        let log = self.log.clone();
        tokio::spawn(async move {
            let until = tokio::time::Instant::now() + RELEASE_WAIT;
            loop {
                let Some(link) = slot.as_mut() else { return };
                let net = matches!(link, Link::Net(_));
                let done = if net {
                    tokio::time::timeout_at(until, link.release())
                        .await
                        .unwrap_or(Err(Error::Busy))
                } else {
                    // ends by itself; given up, the scanner could not be opened again
                    link.release().await
                };
                match done {
                    Ok(()) => {
                        log.info("the scanner let go of the cancelled scan");
                        return;
                    }
                    // over the network it may answer again; a broken USB connection does not
                    Err(e) if !net || tokio::time::Instant::now() + RELEASE_AGAIN >= until => {
                        log.warn(format!(
                            "the scanner did not let go of the cancelled scan, connecting again: {e}"
                        ));
                        *slot = None;
                        return;
                    }
                    Err(_) => tokio::time::sleep(RELEASE_AGAIN).await,
                }
            }
        });
    }

    /// [`scan_with`](Self::scan_with) with `values` in place of the settings when given.
    async fn scan_in(
        &self,
        start: Start,
        progress: impl Fn(ScanProgress) + Send + Sync + 'static,
        values: Option<Settings>,
        stop: &Stop,
    ) -> ScanResult {
        let trigger = start.trigger();
        // A quit has exclusive access until it reconnects. Scans wait for it, but
        // never queue behind another scan. Only mark scanning after the reconnect.
        let Ok(_use) = tokio::time::timeout(Duration::from_secs(30), self.scanner_use.read()).await
        else {
            return ScanResult::nothing(Some(t("error.reconnecting")), self.settings().profile);
        };
        if self
            .scanning
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            self.log.warn("scan refused: another scan runs");
            return ScanResult::nothing(Some(t("error.scan_running")), self.settings().profile);
        }
        let _flag = ScanFlag(&self.scanning);
        let how = match start {
            Start::Button => "panel button",
            Start::Pc => "from the PC",
            Start::Paper => "paper in the feeder",
        };
        // before the scanner is reached: that may take long, or never end
        self.log.info(format!("scan asked for ({how})"));
        self.pressed_early.store(false, Ordering::SeqCst);
        let mut slot: Slot = tokio::select! {
            biased;
            slot = self.session.clone().lock_owned() => slot,
            // nothing was asked of the scanner yet
            () = stop.wait() => return self.cancelled_early(start),
        };
        let connecting = async {
            let state = self.open_into(&mut slot).await;
            self.note_connection(&state);
            let Some(session) = slot.as_mut() else {
                if !stop.asked() {
                    self.log
                        .warn(format!("scan not started: {}", connection_log(&state)));
                }
                return Err(connection_message(&state));
            };
            if trigger == Trigger::Button && !self.follow_panel(session).await {
                return Err(t("scanfolder.scans_itself"));
            }
            Ok(())
        };
        let connected = tokio::select! {
            biased;
            r = connecting => Some(r),
            () = async {
                stop.wait().await;
                tokio::time::sleep(CONNECT_GRACE).await;
            } => None,
        };
        // a button scan goes on as far as the first sheet: that answers the press
        let goes_on = matches!(connected, Some(Ok(()))) && trigger == Trigger::Button;
        if stop.asked() && !goes_on {
            return self.cancelled_early(start);
        }
        if let Some(Err(why)) = connected {
            return ScanResult::nothing(Some(why), self.settings().profile);
        }
        let Some(session) = slot.as_mut() else {
            return ScanResult::nothing(Some(t("error.not_connected")), self.settings().profile);
        };
        let s = values.unwrap_or_else(|| self.settings());
        // the scanner's double feed detection: the profile's choice, on without a profile
        let double_feed = s.active().is_none_or(|p| p.double_feed);
        self.log.info(format!(
            "scan started ({}): {}, {} dpi, {}, {}{}",
            how,
            profile_place(&s),
            s.dpi,
            s.color_mode().log_name(),
            if s.duplex { "both sides" } else { "front only" },
            double_feed_log(double_feed, self.model()),
        ));
        // the automatic profile scans colour at 300 dpi on both sides, whatever the switches say
        let automatic = s.active().is_some_and(|p| p.automatic);
        // the scanner sends colour either way; grey is made in `prepare`
        let settings = if automatic {
            ScanSettings {
                color: true,
                dpi: AUTOMATIC_DPI,
                duplex: true,
                double_feed,
            }
        } else {
            ScanSettings {
                color: s.color,
                dpi: s.dpi,
                duplex: s.duplex,
                double_feed,
            }
        };
        // a resolution the model does not take becomes the nearest one it takes (the iX2500 has
        // no 600 dpi); the pages are prepared at the resolution they come in
        let settings = ScanSettings {
            dpi: session.abilities().nearest_dpi(settings.dpi),
            ..settings
        };
        if !stop.asked() {
            progress(ScanProgress::Scanning);
        }
        // each page is prepared as soon as its sheet is read, while the scanner feeds the next
        let tracker = Arc::new(Tracker::new(progress));
        let prep = Prep {
            upside_down: session.model().upside_down,
            feeder_after_paper: session.model().feeder_after_paper,
            streaks: s.glass_check && s.active().is_none_or(Profile::is_document),
            ..Prep::of(&s, settings.dpi)
        };
        // the cut knows a ScanSnap's background only; elsewhere it could take part of the page
        let prep = Prep {
            crop: prep.crop && session.abilities().background == Background::ScanSnap,
            ..prep
        };
        let (tx, rx) = std::sync::mpsc::channel::<(usize, ToPrepare)>();
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
        let threads = prep_threads(cores, prep.dpi, free_memory());
        let workers = {
            let tracker = tracker.clone();
            let log = self.log.clone();
            tokio::task::spawn_blocking(move || {
                prepare_all(rx, prep.doc_text, threads, &tracker, &log)
            })
        };
        let mut arrived = 0usize;
        let mut keeper = self.keeper(&s, settings.dpi, session.model());
        let scan = session.scan_until(settings, trigger, stop, |page| {
            if let Some(k) = &mut keeper {
                k.page(&page);
            }
            // a send fails only when the workers are gone; the scan then brings nothing
            let page = ToPrepare {
                page,
                opt: prep,
                frame: None,
            };
            let _ = tx.send((arrived, page));
            arrived += 1;
            tracker.arrived();
        });
        let outcome = {
            let overdue = stop.overdue();
            tokio::pin!(scan, overdue);
            let mut between = stop.between();
            loop {
                tokio::select! {
                    biased;
                    r = &mut scan => break Some(r),
                    () = &mut overdue => break None,
                    Ok(()) = between.changed() => tracker.between(*between.borrow_and_update()),
                }
            }
        };
        // the scan is over when it was cancelled in time; else the scanner is told afterwards
        let (outcome, broken) = match outcome {
            None => {
                self.log
                    .warn("the scanner delivers no more, the cancelled scan is not waited for");
                (Err(Error::Cancelled), true)
            }
            Some(Err(e))
                if stop.asked() && !matches!(e, Error::Cancelled) && !worth_telling(&e) =>
            {
                self.log.info(format!("the cancelled scan ended with: {e}"));
                let empty = matches!(e, Error::FeederEmpty);
                (Err(Error::Cancelled), !empty)
            }
            Some(r) => (r, false),
        };
        let cancelled = matches!(outcome, Err(Error::Cancelled));
        drop(tx);
        let kept = match keeper {
            Some(k) => k.done(outcome.is_ok()).await,
            None => Default::default(),
        };
        if !broken {
            for w in session.take_warnings() {
                self.log.warn(format!("USB scan: {w}"));
            }
        }
        tracker.scan_over();
        self.on_glass.store(session.on_glass(), Ordering::SeqCst);
        if outcome.is_ok() && session.take_button_press() {
            self.pressed_early.store(true, Ordering::SeqCst);
        }
        let scanned = Instant::now();
        // paper seen from now on was put in afresh, unless the scan left some in the feeder
        self.paper_watch()
            .scan_ended(matches!(outcome, Ok(()) | Err(Error::FeederEmpty)));
        let other = slot.as_ref().is_some_and(Link::is_other);
        // what the scanner's status says after it refused (the double feed bit is read as for the
        // older Fujitsu scanners; it is logged to learn whether the iX1600 sets it)
        if let Err(Error::Scanner(sense)) = &outcome
            && !other
            && let Some(session) = slot.as_mut()
        {
            match session.status().await {
                Ok(st) => self.log.info(format!(
                    "scanner status after sense {}/{:02x}/{:02x}: double feed bit {}, error code {:02x}",
                    sense.key,
                    sense.asc,
                    sense.ascq,
                    u8::from(st.double_feed()),
                    st.error_code()
                )),
                Err(e) => self.log.warn(format!("scanner status after the error: {e}")),
            }
        }
        let error = match outcome {
            Ok(()) => None,
            Err(Error::Cancelled) if arrived == 0 => {
                self.log.info(CANCELLED_EARLY);
                None
            }
            Err(cause) if arrived > 0 => {
                self.log
                    .warn(format!("scan stopped after {arrived} pages: {cause}"));
                Some(crate::messages::net_error_after_pages(&cause))
            }
            Err(e) => {
                if matches!(e, Error::FeederEmpty) {
                    // the paper was not far enough in: the window says so, nothing went wrong
                    self.log.info(format!("scan: {e}"));
                } else {
                    self.log.error(format!("scan failed: {e}"));
                }
                let usb = slot.as_ref().is_some_and(Link::is_usb);
                let wifi_on = usb && matches!(&e, Error::Scanner(s) if s.is_wifi_on());
                if wifi_on || matches!(e, Error::Unreachable(_) | Error::Timeout(_)) {
                    *slot = None;
                }
                Some(if other && matches!(e, Error::Unreachable(_)) {
                    sane_error(&e, self.model().map_or("SANE", |m| m.name))
                } else if usb {
                    self.usb_error(&e)
                } else {
                    net_error(&e)
                })
            }
        };
        // the counters moved with the sheets fed; the job is released by now
        if broken {
            if trigger == Trigger::Button {
                self.press_cancelled.store(true, Ordering::SeqCst);
            }
            self.release_behind(slot);
        } else {
            if arrived > 0
                && !other
                && let Some(session) = slot.as_mut()
            {
                let read = self.read_counters(session);
                if cancelled {
                    let _ = tokio::time::timeout(COUNTERS_CANCELLED, read).await;
                } else {
                    read.await;
                }
            }
            drop(slot);
        }
        let prepared = match self.while_watching(workers).await {
            Ok(p) => p,
            Err(e) => {
                self.log.error(format!(
                    "page preparation failed, {arrived} pages lost: {e}"
                ));
                Vec::new()
            }
        };
        if arrived > 0 {
            self.log.info(format!(
                "pages ready {:.1} s after the last sheet ({threads} side by side)",
                scanned.elapsed().as_secs_f64()
            ));
        }
        // a scan that ends before the paper does: the pages stay, the window says so
        let short = cut_off_sheets(&prepared);
        if !short.is_empty() {
            self.log.warn(format!(
                "the scan ends before the paper does: sheet {short}"
            ));
        }
        let error = error
            .or_else(|| (!short.is_empty()).then(|| tf("scan.cut_off", &[("sheets", &short)])));
        self.watch_glass(&s, &prepared);
        let pages = self.hold_scan(prepared, &prep, settings.dpi, kept);
        if automatic && let Some(auto) = s.active() {
            // the kinds only: the profiles' names are the user's own
            let ids: Vec<u64> = save_order(&pages, auto.drop_blank)
                .iter()
                .map(|(id, _)| *id)
                .collect();
            let kinds: Vec<&str> = self
                .auto_docs_in(&s, auto, &ids)
                .iter()
                .map(|(_, kind, _)| kind.name())
                .collect();
            if !kinds.is_empty() {
                self.log.info(format!(
                    "automatic profile: {} documents recognised: {}",
                    kinds.len(),
                    kinds.join(", ")
                ));
            }
        }
        if !(pages.is_empty() && (error.is_some() || cancelled)) {
            // a scan that brought nothing has its line above already
            self.log.info(scan_summary(&pages));
        }
        ScanResult {
            pages,
            error,
            profile: s.profile,
            cancelled,
        }
    }

    /// Whether the scanner's glass seems dirty (see [`crate::glass`]); never while the check is
    /// off.
    pub fn glass_dirty(&self) -> bool {
        self.settings().glass_check && self.glass.lock().unwrap_or_else(|p| p.into_inner()).dirty()
    }

    /// Remembers the dark streaks on the sheets just scanned with the settings `s`. With the
    /// check off everything remembered is forgotten.
    fn watch_glass(&self, s: &Settings, pages: &[Prepared]) {
        let mut glass = self.glass.lock().unwrap_or_else(|p| p.into_inner());
        if !s.glass_check {
            *glass = GlassWatch::default();
            return;
        }
        for p in pages {
            if let Some(at) = &p.streaks
                && glass.sheet(p.page.side, at.clone())
            {
                self.log.warn(
                    "a dark line at the same place on several sheets: the scanner's glass may be dirty",
                );
            }
        }
    }

    /// Holds the prepared pages of a scan: turned as the scan as a whole says, without separator
    /// sheets, each with its file in `kept`.
    fn hold_scan(
        &self,
        prepared: Vec<Prepared>,
        prep: &Prep,
        dpi: u16,
        mut kept: rescue::Kept,
    ) -> Vec<PageInfo> {
        if prep.mode == lectoscan_doc::tone::Mode::Auto && !prepared.is_empty() {
            self.log.info(tone_summary(&prepared));
        }
        let turns = final_turns(&prepared);
        let hints = page_hints(&prepared, &turns, prep);
        let marks = if prep.separators {
            let seen: Vec<ScanPage> = prepared
                .iter()
                .map(|p| ScanPage {
                    sheet: p.page.sheet,
                    blank: p.blank,
                    codes: p.codes.clone(),
                    patch: p.patch,
                })
                .collect();
            let marks = split::find_separators(&seen);
            self.log.info(separator_summary(&seen, &marks));
            marks
        } else if prep.documents {
            let seen: Vec<split::ReadPage> = prepared
                .iter()
                .map(|p| split::ReadPage {
                    sheet: p.page.sheet,
                    blank: p.blank,
                    no: p.page_no,
                    head: p.fields.as_ref().and_then(|f| {
                        (f.subject.is_some() || f.doc_type.is_some())
                            .then(|| Some((f.sender.clone()?, f.date?)))?
                    }),
                })
                .collect();
            let marks = split::find_documents(&seen);
            self.log.info(document_summary(&seen, &marks));
            marks
        } else {
            vec![Mark::Doc { nr: 0, name: None }; prepared.len()]
        };
        // a separator sheet stays on the disk with the page after it: opened again, the stack is
        // split as it was
        let mut separators = Vec::new();
        let mut pages: Vec<StoredScan> = prepared
            .into_iter()
            .zip(turns)
            .zip(hints)
            .zip(marks)
            .filter_map(|(((p, turn), hints), mark)| {
                let own = kept.remove(&(p.page.sheet, p.page.side == Side::Back));
                separators.extend(own.clone());
                // the separator sheet is never saved
                let Mark::Doc { nr, name } = mark else {
                    return None;
                };
                Some(StoredScan {
                    kept: std::mem::take(&mut separators),
                    own,
                    page: p.page,
                    turn,
                    blank: p.blank,
                    fields: p.fields,
                    ccitt: p.ccitt,
                    part: nr,
                    part_name: name.map(Arc::from),
                    kind: p.kind,
                    raw: p.raw.map(|jpeg| Raw {
                        jpeg: jpeg.into(),
                        made_with: prep.page_options(),
                        frame: None,
                    }),
                    card: p.card,
                    marks: hints,
                })
            })
            .collect();
        // separator sheets at the end of the stack
        match pages.last_mut() {
            Some(last) => last.kept.append(&mut separators),
            None => self.forget_files(separators),
        }
        self.store(pages, dpi)
    }

    fn store(&self, pages: Vec<StoredScan>, dpi: u16) -> Vec<PageInfo> {
        let scan = self.scans.fetch_add(1, Ordering::SeqCst) + 1;
        let scanned = now_local();
        let scanner = self.model();
        // the scan's documents numbered across scans: its document 0 continues the last one
        let mut parts = self.parts.lock().unwrap_or_else(|p| p.into_inner());
        let (mut current, mut last) = *parts;
        let mut numbers: BTreeMap<u32, u64> = BTreeMap::new();
        let mut map = self.pages.lock().unwrap_or_else(|p| p.into_inner());
        let infos = pages
            .into_iter()
            .map(|kept| {
                let StoredScan {
                    page: p,
                    turn: rotate,
                    blank,
                    fields,
                    ccitt,
                    part,
                    part_name,
                    kind,
                    raw,
                    card,
                    marks,
                    kept,
                    own,
                } = kept;
                current = match part {
                    0 => current,
                    nr => *numbers.entry(nr).or_insert_with(|| {
                        last += 1;
                        last
                    }),
                };
                let id = self.next_id.fetch_add(1, Ordering::SeqCst);
                let side = match p.side {
                    Side::Front => "front",
                    Side::Back => "back",
                };
                let info = PageInfo {
                    keep: None,
                    id,
                    sheet: p.sheet,
                    side,
                    width: p.width,
                    height: p.height,
                    rotate,
                    blank,
                };
                map.insert(
                    id,
                    StoredPage {
                        jpeg: p.jpeg.into(),
                        ccitt: ccitt.map(Into::into),
                        width: p.width,
                        height: p.height,
                        dpi,
                        doc: fields.map(Arc::new),
                        sheet: (scan, p.sheet),
                        side,
                        part: current,
                        part_name,
                        kind,
                        raw,
                        scanned,
                        scanner,
                        review: review::Review {
                            card: card.map(Arc::new),
                            marks,
                            ..Default::default()
                        },
                        kept,
                        on_disk: own.is_some(),
                        own: own.into_iter().collect(),
                        joint: None,
                    },
                );
                info
            })
            .collect();
        *parts = (current, last);
        infos
    }

    /// The JPEG of a page, if it still exists.
    pub fn page_jpeg(&self, id: u64) -> Option<Vec<u8>> {
        let map = self.pages.lock().unwrap_or_else(|p| p.into_inner());
        map.get(&id).map(|p| p.jpeg.to_vec())
    }

    /// The pages in `order` (id, clockwise turn) built in memory, nothing saved: one PDF (with
    /// a text layer when `ocr` is on and text recognition is there) or one JPEG per page, turned
    /// upright. For handing a scan to another program (eSCL); the pages stay held.
    pub async fn render(
        &self,
        order: &[(u64, u16)],
        format: Format,
        ocr: bool,
    ) -> Result<Vec<Vec<u8>>, String> {
        let pages: Vec<(StoredPage, u16)> = {
            let map = self.pages.lock().unwrap_or_else(|p| p.into_inner());
            order
                .iter()
                .map(|(id, turn)| {
                    map.get(id)
                        .map(|p| (p.clone(), *turn))
                        .ok_or_else(|| t("error.page_gone"))
                })
                .collect::<Result<_, _>>()?
        };
        let log = self.log.clone();
        let (files, run) = tokio::task::spawn_blocking(move || match format {
            Format::Pdf => {
                let meta = plain_pdf_meta("Scan", &pages);
                build_pdf(
                    &pages,
                    ocr,
                    false,
                    Compression::default(),
                    &meta,
                    None,
                    &log,
                )
                .map(|(pdf, _, run)| (vec![pdf], run))
            }
            Format::Jpeg => build_jpegs(&pages).map(|f| (f, TextRun::default())),
        })
        .await
        .map_err(|e| tf("error.pdf_failed", &[("error", &e.to_string())]))??;
        self.note_text_run(ocr && format == Format::Pdf, run);
        Ok(files)
    }

    /// Says once in the log that the text recognition `wanted` for a PDF is not there (no
    /// Tesseract or no language for it), so the PDF has no text; again only after it read text
    /// once more.
    fn note_text_run(&self, wanted: bool, run: TextRun) {
        if !wanted {
            return;
        }
        if run.missing > 0 {
            if !self.ocr_missing_told.swap(true, Ordering::SeqCst) {
                self.log.warn(OCR_MISSING);
            }
        } else if run.read > 0 {
            self.ocr_missing_told.store(false, Ordering::SeqCst);
        }
    }

    /// Forgets pages (after saving or discarding), also on the disk.
    pub fn discard(&self, ids: &[u64]) {
        let files = self.let_go(ids);
        self.forget_files(files);
    }

    /// How many scanned pages are held (not yet discarded), for tests and diagnostics.
    pub fn held_pages(&self) -> usize {
        self.pages.lock().unwrap_or_else(|p| p.into_inner()).len()
    }

    /// The file name for the held `pages` (in their order; none: the next scan) from the
    /// active profile's pattern; `{nr}` counts past the files of its format already in its
    /// folder. The document's placeholders (`{docdate}`, `{sender}` …) come from the first of
    /// `pages` that was the first page of its scan.
    pub fn suggested_name(&self, pages: &[u64]) -> String {
        self.suggested_in(&Target::active(&self.settings()), &self.doc_parts(pages))
    }

    /// Like [`suggested_name`](Self::suggested_name) with the profile `p`'s folder, pattern and
    /// format.
    pub fn suggested_name_for(&self, p: &Profile, pages: &[u64]) -> String {
        self.suggested_in(&Target::of(p), &self.doc_parts(pages))
    }

    /// What the document of `pages` says about itself, the kind in the user's language: from
    /// the first of them that holds it (the first page of a scan), with the user's corrections
    /// (see [`Core::review_set`]).
    fn doc_parts(&self, pages: &[u64]) -> DocParts {
        let (mut doc, _, edits) = self.doc_review(pages);
        if let Some(e) = edits {
            e.apply_to_parts(&mut doc);
        }
        doc
    }

    fn suggested_in(&self, target: &Target, doc: &DocParts) -> String {
        self.suggested_besides(target, doc, &[])
    }

    /// Like [`suggested_in`](Self::suggested_in); `{nr}` also counts past the names in `taken`
    /// (given to the documents saved before in the same go, which Paperless-ngx may have taken
    /// without a file in the folder), and past those of a profile without a folder (see
    /// [`History::name_given`]).
    fn suggested_besides(&self, target: &Target, doc: &DocParts, taken: &[String]) -> String {
        let t = now_local();
        let now = (t.year(), t.month().into(), t.day(), t.hour(), t.minute());
        let dir = &target.folder;
        // without a folder there are no files to count past
        let given = (!target.into_folder).then(|| {
            self.history
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .clone()
        });
        let used = |n: &str| {
            taken.iter().any(|t| t == n)
                || given
                    .as_ref()
                    .is_some_and(|h| h.was_given(&target.profile, n))
        };
        match target.format {
            Format::Pdf => file_name_with(&target.name_pattern, now, doc, |n| {
                used(n) || dir.join(format!("{n}.pdf")).exists()
            }),
            Format::Jpeg => file_name_with(&target.name_pattern, now, doc, |n| {
                used(n)
                    || dir.join(format!("{n}.jpg")).exists()
                    || dir.join(format!("{n}_01.jpg")).exists()
            }),
        }
    }

    /// The held pages of `order` as splitting sees them.
    fn pieces(&self, order: &[(u64, u16)]) -> Result<Vec<Piece>, String> {
        let map = self.pages.lock().unwrap_or_else(|p| p.into_inner());
        order
            .iter()
            .map(|(id, rotate)| {
                let p = map.get(id).ok_or_else(|| t("error.page_gone"))?;
                Ok(Piece {
                    id: *id,
                    rotate: *rotate,
                    sheet: p.sheet,
                    doc: p.part,
                    name: p.part_name.clone(),
                })
            })
            .collect()
    }

    /// The documents the pages of `order` (id, turn) become with `target`'s splitting.
    fn parts_of(&self, order: &[(u64, u16)], target: &Target) -> Result<Vec<Part>, String> {
        Ok(split::parts(
            &self.pieces(order)?,
            target.split,
            target.split_pages,
        ))
    }

    /// How many pages each document has that saving `pages` (in this order) with the active
    /// profile makes; one entry when it does not split. Pages no longer held are left out.
    pub fn part_sizes(&self, pages: &[u64]) -> Vec<usize> {
        let s = self.settings();
        match s.active().filter(|p| p.automatic) {
            Some(auto) => self.auto_sizes(&s, auto, pages),
            None => self.sizes_with(&Target::active(&s), pages),
        }
    }

    /// Like [`part_sizes`](Self::part_sizes) with the profile `p`. For the automatic profile:
    /// its documents (see [`auto_docs`](Self::auto_docs)).
    pub fn part_sizes_for(&self, p: &Profile, pages: &[u64]) -> Vec<usize> {
        if p.automatic {
            return self.auto_sizes(&self.settings(), p, pages);
        }
        self.sizes_with(&Target::of(p), pages)
    }

    fn auto_sizes(&self, s: &Settings, auto: &Profile, pages: &[u64]) -> Vec<usize> {
        self.auto_docs_in(s, auto, pages)
            .iter()
            .map(|(pages, _, _)| pages.len())
            .collect()
    }

    /// The documents the held `pages` (in this order) become with the automatic profile `auto`:
    /// split as it says (at separator sheets, unless chosen otherwise), each with what its first
    /// page was recognised as (a document when it was not scanned with the automatic profile)
    /// and the profile it is saved with (see [`crate::profiles::choose`]). Pages no longer held
    /// are left out.
    pub fn auto_docs(&self, auto: &Profile, pages: &[u64]) -> Vec<AutoDoc> {
        self.auto_docs_in(&self.settings(), auto, pages)
            .into_iter()
            .map(|(pages, kind, profile)| AutoDoc {
                pages,
                kind: kind_key(kind),
                kind_name: kind_name(kind),
                profile: profile.as_ref().map(|p| p.id.clone()).unwrap_or_default(),
                targets: profile.as_ref().map(targets_text).unwrap_or_default(),
                profile_name: profile.map(|p| p.name).unwrap_or_default(),
            })
            .collect()
    }

    /// [`auto_docs`](Self::auto_docs) with the settings `s`: the pages, kind and profile of each
    /// document.
    fn auto_docs_in(
        &self,
        s: &Settings,
        auto: &Profile,
        pages: &[u64],
    ) -> Vec<(Vec<u64>, DocKind, Option<Profile>)> {
        let (held, kinds): (Vec<(u64, u16)>, BTreeMap<u64, DocKind>) = {
            let map = self.pages.lock().unwrap_or_else(|p| p.into_inner());
            let held = pages
                .iter()
                .filter(|id| map.contains_key(id))
                .map(|id| (*id, 0))
                .collect();
            let kinds = pages
                .iter()
                .filter_map(|id| Some((*id, map.get(id)?.kind?)))
                .collect();
            (held, kinds)
        };
        let Ok(pieces) = self.pieces(&held) else {
            return Vec::new();
        };
        split::parts(&pieces, auto.splits(), auto.pages_per_part())
            .into_iter()
            .map(|part| {
                let ids: Vec<u64> = part.pages.iter().map(|(id, _)| *id).collect();
                // blank pages have no kind: the first page that has one tells
                let kind = ids
                    .iter()
                    .find_map(|id| kinds.get(id).copied())
                    .unwrap_or(DocKind::Document);
                (ids, kind, choose(&s.profiles, kind).cloned())
            })
            .collect()
    }

    fn sizes_with(&self, target: &Target, pages: &[u64]) -> Vec<usize> {
        let held: Vec<(u64, u16)> = {
            let map = self.pages.lock().unwrap_or_else(|p| p.into_inner());
            pages
                .iter()
                .filter(|id| map.contains_key(id))
                .map(|id| (*id, 0))
                .collect()
        };
        self.parts_of(&held, target)
            .unwrap_or_default()
            .iter()
            .map(|p| p.pages.len())
            .collect()
    }

    /// The profile `id` and `false`; when it no longer exists, the active one and `true` (the
    /// caller says so).
    pub fn bound_profile(&self, id: &str) -> (Profile, bool) {
        let s = self.settings();
        if let Some(p) = s.profiles.iter().find(|p| p.id == id) {
            return (p.clone(), false);
        }
        let active = s
            .active()
            .cloned()
            .unwrap_or_else(|| Profile::from_settings(&s, ""));
        (active, true)
    }

    /// Writes the pages in `order` (id, clockwise rotation) into the active profile's folder, as
    /// its format says: one PDF, or one JPEG per page (see [`save_pdf_in`](Self::save_pdf_in)).
    /// With text recognition switched on, each PDF page gets an invisible text layer (read off
    /// the async threads, as turned for the PDF); pages that cannot be read, or a system without
    /// text recognition, give pages without text. Never overwrites; on failure the pages stay
    /// so saving can be retried.
    ///
    /// A profile that sends its PDFs to Paperless-ngx uploads them once built (and with "both"
    /// keeps a copy in the folder first). When the upload fails the PDF goes into the folder
    /// instead and [`Saved::paperless_error`] says why: a scan is never lost.
    pub async fn save_pdf(
        &self,
        order: &[(u64, u16)],
        name: Option<&str>,
    ) -> Result<Saved, String> {
        let target = Target::active(&self.settings());
        let folder = target.folder.clone();
        self.save_into(order, name, &folder, target).await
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
    ) -> Result<Saved, String> {
        self.save_into(order, name, folder, Target::active(&self.settings()))
            .await
    }

    /// Like [`save_pdf`](Self::save_pdf) with the profile `p`'s folder, file name pattern,
    /// format and text recognition instead of the active profile's: a button scan saves with
    /// the profile it was made with.
    pub async fn save_as(
        &self,
        order: &[(u64, u16)],
        name: Option<&str>,
        p: &Profile,
    ) -> Result<Saved, String> {
        self.save_into(order, name, &p.folder, Target::of(p)).await
    }

    /// Like [`save_pdf`](Self::save_pdf), split into several PDFs as the active profile says
    /// (see [`crate::split`]); see [`save_parts_as`](Self::save_parts_as).
    pub async fn save_parts(
        &self,
        order: &[(u64, u16)],
        name: Option<&str>,
    ) -> Result<SavedParts, String> {
        self.save_parts_with(&self.settings(), order, name, None)
            .await
    }

    /// Like [`save_parts`](Self::save_parts) with the settings `s` of the moment the user asked
    /// for it, into `folder` instead of the profile's (the automatic profile ignores it: each
    /// document goes to its own profile's folder).
    pub async fn save_parts_with(
        &self,
        s: &Settings,
        order: &[(u64, u16)],
        name: Option<&str>,
        folder: Option<&Path>,
    ) -> Result<SavedParts, String> {
        if let Some(auto) = s.active().filter(|p| p.automatic).cloned() {
            return self.save_auto(order, auto, &[]).await;
        }
        let target = Target::active(s);
        let folder = folder.map_or_else(|| target.folder.clone(), Path::to_path_buf);
        self.save_parts_into(order, name, &folder, target).await
    }

    /// Like [`save_pdf_in`](Self::save_pdf_in), split as the active profile says.
    pub async fn save_parts_in(
        &self,
        order: &[(u64, u16)],
        name: Option<&str>,
        folder: &Path,
    ) -> Result<SavedParts, String> {
        self.save_parts_with(&self.settings(), order, name, Some(folder))
            .await
    }

    /// Like [`save_as`](Self::save_as), split into several PDFs as the profile `p` says: at
    /// separator sheets, after every sheet or every few pages. One document is saved as
    /// [`save_as`](Self::save_as) does. Of several, each gets a name: the one its separator
    /// code gives; else, when `name` is the suggestion (or none), its own suggestion from the
    /// pattern (its own `{nr}` and the text of its own first page); else `name` with `_01`,
    /// `_02` … The documents are saved one after the other; when one fails, those before it
    /// stay saved and [`SavedParts::error`] says why, the pages from it on stay held. When the
    /// first fails, nothing was saved and it is an error.
    pub async fn save_parts_as(
        &self,
        order: &[(u64, u16)],
        name: Option<&str>,
        p: &Profile,
    ) -> Result<SavedParts, String> {
        if p.automatic {
            return self.save_auto(order, p.clone(), &[]).await;
        }
        self.save_parts_into(order, name, &p.folder, Target::of(p))
            .await
    }

    /// Like [`save_parts_as`](Self::save_parts_as) for a place that takes what the others did not:
    /// when it fails too, the document is not kept for it (see [`with_outbox`](Self::with_outbox)).
    pub async fn save_parts_instead(
        &self,
        order: &[(u64, u16)],
        name: Option<&str>,
        p: &Profile,
    ) -> Result<SavedParts, String> {
        let target = Target {
            keep: false,
            ..Target::of(p)
        };
        self.save_parts_into(order, name, &p.folder, target).await
    }

    /// The targets to tick before saving with the profile `p` when it asks after the scan: its
    /// own targets, then the further folders of the settings, then folders chosen with it
    /// before; each once. Ticked as chosen last with `p`, else its own targets. Paperless-ngx
    /// only for a PDF profile with an address; nothing for the automatic profile (each of its
    /// documents goes where its own profile says).
    pub fn target_choices(&self, p: &Profile) -> Vec<TargetChoice> {
        if p.automatic {
            return Vec::new();
        }
        let s = self.settings();
        // the stored profile knows the choice made last
        let last = s
            .profiles
            .iter()
            .find(|q| q.id == p.id)
            .map_or_else(|| p.last_targets.clone(), |q| q.last_targets.clone());
        let own = effective_targets(p);
        let paperless_ok = p.format == Format::Pdf && !p.paperless_url.trim().is_empty();
        let mut list: Vec<SaveTarget> = own.clone();
        list.extend(s.favorite_folders.iter().cloned().map(SaveTarget::folder));
        list.extend(last.iter().filter(|t| t.path().is_some()).cloned());
        if paperless_ok {
            list.push(SaveTarget::Paperless);
        }
        let webdav_ok = !p.webdav_url.trim().is_empty();
        if webdav_ok {
            list.push(SaveTarget::Webdav);
        }
        let s3_ok = !p.s3.bucket.trim().is_empty();
        if s3_ok {
            list.push(SaveTarget::S3);
        }
        let list = clean_targets(list);
        let same = |a: &SaveTarget, b: &SaveTarget| match (a.path(), b.path()) {
            (Some(x), Some(y)) => same_folder(x, y),
            _ => a == b,
        };
        let ticked = if last.is_empty() { &own } else { &last };
        list.into_iter()
            .filter(|t| match t {
                SaveTarget::Folder { .. } => true,
                SaveTarget::Paperless => paperless_ok,
                SaveTarget::Webdav => webdav_ok,
                SaveTarget::S3 => s3_ok,
            })
            .map(|target| TargetChoice {
                name: match &target {
                    SaveTarget::Folder { path } => short_folder(path),
                    SaveTarget::Paperless => t("targets.paperless"),
                    SaveTarget::Webdav => t("targets.webdav"),
                    SaveTarget::S3 => t("targets.s3"),
                },
                path: target
                    .path()
                    .map(|p| p.display().to_string())
                    .unwrap_or_default(),
                on: ticked.iter().any(|x| same(x, &target)),
                own: own.iter().any(|x| same(x, &target)),
                target,
            })
            .collect()
    }

    /// Like [`save_parts_as`](Self::save_parts_as), into the `targets` chosen after the scan
    /// instead of the profile's own (see [`target_choices`](Self::target_choices)); the first
    /// folder among them is the main one. The choice is remembered for `p` once saving worked
    /// (also when a later document of a split scan failed). No target is an error; the
    /// automatic profile ignores the choice.
    pub async fn save_parts_to(
        &self,
        order: &[(u64, u16)],
        name: Option<&str>,
        p: &Profile,
        targets: &[SaveTarget],
    ) -> Result<SavedParts, String> {
        if p.automatic {
            return self.save_auto(order, p.clone(), &[]).await;
        }
        let chosen = clean_targets(targets.to_vec());
        if chosen.is_empty() {
            return Err(t("targets.none"));
        }
        for f in chosen.iter().filter_map(SaveTarget::path) {
            self.log.protect_path(f);
        }
        let mut there = p.clone();
        there.set_targets(chosen.clone());
        self.log.info(format!(
            "saving to {} targets chosen after the scan",
            chosen.len()
        ));
        let saved = self
            .save_parts_into(order, name, &there.folder, Target::of(&there))
            .await?;
        self.remember_targets(&p.id, chosen);
        Ok(saved)
    }

    /// Remembers `targets` as the choice made last with the profile `id` (see
    /// [`Profile::last_targets`]). A failure to store it is not worth an error: the document is
    /// saved.
    fn remember_targets(&self, id: &str, targets: Vec<SaveTarget>) {
        let mut s = self.settings();
        let Some(p) = s.profiles.iter_mut().find(|p| p.id == id) else {
            return;
        };
        if p.last_targets == targets {
            return;
        }
        p.last_targets = targets;
        if let Err(e) = self.store_settings(s) {
            self.log
                .warn(format!("the targets chosen were not remembered: {e}"));
        }
    }

    /// Saves the pages of `order` (id, turn) with the automatic profile `auto`: each of its
    /// documents (see [`auto_docs`](Self::auto_docs)) with the profile for its kind, or the one
    /// `choices` names for it (by the id of its first page; a profile that no longer exists, or
    /// the automatic one, counts as no choice). Each document is saved as that profile saves
    /// (see [`save_parts_as`](Self::save_parts_as)): its folder, names, format and destination,
    /// its own splitting, and its pages prepared as it would have prepared them (cut, cleaned,
    /// its colour mode). Resolution and sides are the scan's.
    ///
    /// The documents are saved one after the other; when one fails, those before it stay saved
    /// and [`SavedParts::error`] says why, the pages from it on stay held. When the first fails,
    /// nothing was saved and it is an error.
    pub async fn save_auto(
        &self,
        order: &[(u64, u16)],
        auto: Profile,
        choices: &[(u64, String)],
    ) -> Result<SavedParts, String> {
        let s = self.settings();
        let ids: Vec<u64> = order.iter().map(|(id, _)| *id).collect();
        let docs = self.auto_docs_in(&s, &auto, &ids);
        if docs.is_empty() {
            return Err(t("error.page_gone"));
        }
        let turn: BTreeMap<u64, u16> = order.iter().copied().collect();
        let mut plan: Vec<(Vec<(u64, u16)>, Profile)> = Vec::new();
        let mut switched = 0;
        for (pages, _, found) in &docs {
            let chosen = choices
                .iter()
                .find(|(first, _)| pages.first() == Some(first))
                .and_then(|(_, id)| s.profiles.iter().find(|p| p.id == *id && !p.automatic));
            if chosen.is_some_and(|c| found.as_ref().is_none_or(|f| f.id != c.id)) {
                switched += 1;
            }
            let Some(p) = chosen.or(found.as_ref()) else {
                return Err(t("profiles.last_normal"));
            };
            let part = pages
                .iter()
                .map(|id| (*id, turn.get(id).copied().unwrap_or(0)))
                .collect();
            plan.push((part, p.clone()));
        }
        let kinds: Vec<&str> = docs.iter().map(|(_, kind, _)| kind.name()).collect();
        self.log.info(format!(
            "automatic profile: saving {} documents: {}{}",
            docs.len(),
            kinds.join(", "),
            if switched > 0 {
                format!(" ({switched} with another profile, chosen by hand)")
            } else {
                String::new()
            }
        ));
        let mut out = SavedParts::default();
        for (i, (pages, p)) in plan.iter().enumerate() {
            let result = self
                .save_parts_into(pages, None, &p.folder, Target::chosen(p))
                .await;
            let failed = match result {
                Ok(done) => {
                    let mut ids = done.done.iter().copied();
                    for part in &done.parts {
                        let own: Vec<u64> = ids.by_ref().take(part.pages).collect();
                        self.settled(part, &own);
                    }
                    out.parts.extend(done.parts);
                    out.done.extend(done.done);
                    done.error
                }
                Err(e) if out.parts.is_empty() => return Err(e),
                Err(e) => Some(e),
            };
            if let Some(e) = failed {
                self.log.warn(format!(
                    "{i} of {} documents of the automatic profile saved, the rest stays unsaved",
                    plan.len()
                ));
                out.error = Some(tf(
                    "split.partly_saved",
                    &[
                        ("done", &i.to_string()),
                        ("total", &plan.len().to_string()),
                        ("error", &e),
                    ],
                ));
                break;
            }
        }
        Ok(out)
    }

    async fn save_parts_into(
        &self,
        order: &[(u64, u16)],
        name: Option<&str>,
        folder: &Path,
        target: Target,
    ) -> Result<SavedParts, String> {
        let parts = self.parts_of(order, &target)?;
        if parts.len() <= 1 {
            let saved = self.save_into(order, name, folder, target).await?;
            return Ok(SavedParts {
                parts: vec![saved],
                done: order.iter().map(|(id, _)| *id).collect(),
                error: None,
            });
        }
        let ids = |part: &Part| -> Vec<u64> { part.pages.iter().map(|(id, _)| *id).collect() };
        let typed = name
            .map(str::trim)
            .map(|n| n.strip_suffix(".pdf").unwrap_or(n))
            .filter(|n| !n.is_empty());
        // a name typed by hand is numbered; the suggestion (for all pages, or the first
        // document's) gives way to each document's own
        let own_names = typed.is_none_or(|n| {
            let all: Vec<u64> = order.iter().map(|(id, _)| *id).collect();
            n == self.suggested_in(&target, &self.doc_parts(&all))
                || n == self.suggested_in(&target, &self.doc_parts(&ids(&parts[0])))
        });
        let stems = typed
            .filter(|_| !own_names)
            .map(|n| numbered_stems(n, parts.len()));
        self.log.info(format!(
            "saving {} documents of {} pages",
            parts.len(),
            parts
                .iter()
                .map(|p| p.pages.len().to_string())
                .collect::<Vec<_>>()
                .join(", ")
        ));
        let mut out = SavedParts::default();
        let mut taken: Vec<String> = Vec::new();
        for (i, part) in parts.iter().enumerate() {
            let name = match (&part.name, &stems) {
                (Some(n), _) => n.clone(),
                (None, Some(stems)) => stems[i].clone(),
                (None, None) => {
                    self.suggested_besides(&target, &self.doc_parts(&ids(part)), &taken)
                }
            };
            taken.push(name.clone());
            match self
                .save_into(&part.pages, Some(&name), folder, target.clone())
                .await
            {
                Ok(saved) => {
                    self.settled(&saved, &ids(part));
                    out.parts.push(saved);
                    out.done.extend(ids(part));
                }
                Err(e) if out.parts.is_empty() => return Err(e),
                Err(e) => {
                    self.log.warn(format!(
                        "{} of {} documents saved, the rest stays unsaved",
                        out.parts.len(),
                        parts.len()
                    ));
                    out.error = Some(tf(
                        "split.partly_saved",
                        &[
                            ("done", &out.parts.len().to_string()),
                            ("total", &parts.len().to_string()),
                            ("error", &e),
                        ],
                    ));
                    break;
                }
            }
        }
        Ok(out)
    }

    /// One of several documents is saved: its pages go at once, so that after a crash in the
    /// middle of the stack it is not saved a second time. One that waits to be sent is as safe,
    /// but the service writes its pages into the fallback folder besides.
    fn settled(&self, saved: &Saved, pages: &[u64]) {
        let sent_later = saved.waiting + saved.asks > 0 && !self.keeps_always();
        if !saved.nowhere || sent_later {
            self.discard(pages);
        }
    }

    async fn save_into(
        &self,
        order: &[(u64, u16)],
        name: Option<&str>,
        folder: &Path,
        target: Target,
    ) -> Result<Saved, String> {
        // what was saved; " with text recognition" only when the text was really read
        let what = |text: bool| {
            format!(
                "{} {} as {}{}{}",
                order.len(),
                if order.len() == 1 { "page" } else { "pages" },
                match target.format {
                    Format::Pdf => "PDF",
                    Format::Jpeg => "JPEG",
                },
                if text { " with text recognition" } else { "" },
                // PDF/A is the default and not mentioned
                if target.locked() {
                    " with password"
                } else {
                    ""
                }
            )
        };
        let raw = self.raw_pages(order);
        match self.write_files(order, name, folder, &target).await {
            Ok(Written {
                mut saved,
                files,
                name,
                text,
                undelivered,
            }) => {
                let what = what(text);
                saved.files.clone_from(&files);
                saved.pages = order.len();
                saved.profile.clone_from(&target.profile);
                let id = self.remember_saved(&saved, files, name.clone(), order.len(), &target);
                if let Some(u) = undelivered {
                    let error = u.error.clone();
                    self.keep_undelivered(&mut saved, u, id, &target).await;
                    if saved.nowhere && saved.waiting + saved.asks == 0 {
                        // the pages stay for another try
                        self.log.error(format!("saving {what} failed: {error}"));
                        return Err(error);
                    }
                }
                if !target.into_folder {
                    self.store_history(|h| h.name_given(&target.profile, &name));
                }
                if let Some(task) = &saved.paperless_task {
                    // the task id is redacted like every id; it still tells two uploads apart
                    let mut left_out = String::new();
                    if !saved.paperless_missing.is_empty() {
                        left_out.push_str(&format!(
                            ", {} names not found there and left out",
                            saved.paperless_missing.len()
                        ));
                    }
                    if !saved.paperless_not_allowed.is_empty() {
                        left_out.push_str(&format!(
                            ", {} names not allowed to look up and left out",
                            saved.paperless_not_allowed.len()
                        ));
                    }
                    self.log.info(format!(
                        "sent {what} to Paperless-ngx, task {task}{left_out}"
                    ));
                }
                if !saved.webdav.is_empty() {
                    self.log
                        .info(format!("uploaded {what} to the WebDAV server"));
                }
                if !saved.s3.is_empty() {
                    self.log.info(format!("uploaded {what} to the S3 storage"));
                }
                if let Some(path) = &saved.path {
                    // the main folder, or the first other one when it failed
                    let dir = match path.parent() {
                        Some(p) if !same_folder(p, folder) => p.to_path_buf(),
                        _ => folder.to_path_buf(),
                    };
                    let mut copies: Vec<&Path> = Vec::new();
                    for p in saved.copies.iter().filter_map(|c| c.parent()) {
                        if !copies.contains(&p) {
                            copies.push(p);
                        }
                    }
                    self.log.info(format!(
                        "saved {what} into folder \"{}\"{}",
                        folder_name(&dir),
                        if copies.is_empty() {
                            String::new()
                        } else {
                            format!(", a copy into {} more folders", copies.len())
                        }
                    ));
                    self.remember_folder(&dir);
                }
                self.keep_raw(id, raw).await;
                Ok(saved)
            }
            Err(e) => {
                self.log
                    .error(format!("saving {} failed: {e}", what(false)));
                Err(e)
            }
        }
    }

    async fn write_files(
        &self,
        order: &[(u64, u16)],
        name: Option<&str>,
        folder: &Path,
        target: &Target,
    ) -> Result<Written, String> {
        let ids: Vec<u64> = order.iter().map(|(id, _)| *id).collect();
        let doc = self.doc_parts(&ids);
        let shown = {
            let (read, card, edits) = self.doc_review(&ids);
            review::Shown { read, card, edits }
        };
        let name = match name.map(str::trim).filter(|n| !n.is_empty()) {
            Some(n) => n.to_owned(),
            None => self.suggested_in(target, &doc),
        };
        let format = target.format;
        let ext = match format {
            Format::Pdf => "pdf",
            Format::Jpeg => "jpg",
        };
        let name = name
            .strip_suffix(&format!(".{ext}"))
            .unwrap_or(&name)
            .replace(['<', '>', ':', '"', '/', '\\', '|', '?', '*'], "_");
        // typed, or a long subject
        let name = crate::files::fit(&name).to_owned();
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
        let pages = match target.prep {
            Some(opt) => tokio::task::spawn_blocking(move || {
                pages
                    .into_iter()
                    .map(|(p, rotate)| (prepare_again(p, opt), rotate))
                    .collect()
            })
            .await
            .map_err(|e| tf("error.pdf_failed", &[("error", &e.to_string())]))?,
            None => pages,
        };
        match format {
            Format::Pdf => {
                let lookup = target.locked().then(|| {
                    (
                        self.secrets.clone(),
                        target.profile.clone(),
                        target.profile_name.clone(),
                    )
                });
                let ocr = target.ocr;
                let extracts = target.extracts();
                let compression = target.compression;
                let log = self.log.clone();
                let meta = pdf_meta(&name, &pages, &doc, target);
                let (bytes, texts, run) = tokio::task::spawn_blocking(move || {
                    // without its password a protected PDF is not written at all (never
                    // unprotected); asking the store may block, hence off the async threads
                    let password = match lookup {
                        Some((store, id, name)) => Some(stored_password(&*store, &id, &name)?),
                        None => None,
                    };
                    build_pdf(
                        &pages,
                        ocr,
                        extracts,
                        compression,
                        &meta,
                        password.as_deref(),
                        &log,
                    )
                })
                .await
                .map_err(|e| tf("error.pdf_failed", &[("error", &e.to_string())]))??;
                self.note_text_run(ocr, run);
                let (mut saved, faults, error) = self
                    .deliver_pdf(folder, &name, &bytes, target, doc.date)
                    .await;
                let undelivered = (!faults.is_empty()).then(|| outbox::Undelivered {
                    ext: "pdf",
                    stems: vec![name.clone()],
                    files: vec![bytes],
                    pattern: saved
                        .nowhere
                        .then(|| with_doc_parts(&target.name_pattern, &doc)),
                    created: doc.date,
                    beside: self.beside(&saved, target, &faults, &texts, &shown),
                    faults,
                    error,
                    title: name.clone(),
                    pages: order.len(),
                });
                if !saved.nowhere {
                    self.extract(&mut saved, target, &texts, &shown);
                }
                let files = saved.path.iter().cloned().collect();
                Ok(Written {
                    saved,
                    files,
                    name,
                    text: ocr && run.read > 0,
                    undelivered,
                })
            }
            // every folder gets the pages under the main folder's names; a folder that fails
            // does not stop the others
            Format::Jpeg => {
                let extracts = target.extracts();
                let log = self.log.clone();
                let (jpegs, texts) = tokio::task::spawn_blocking(move || {
                    let files = build_jpegs(&pages)?;
                    let texts = if extracts {
                        read_texts(&pages, &log).0
                    } else {
                        Vec::new()
                    };
                    Ok::<_, String>((files, texts))
                })
                .await
                .map_err(|e| tf("error.jpeg_failed", &[("error", &e.to_string())]))??;
                let pattern = with_doc_parts(&target.name_pattern, &doc);
                let mut by_folder: Vec<Vec<PathBuf>> = Vec::new();
                let mut failed: Vec<String> = Vec::new();
                let mut faults: Vec<outbox::Fault> = Vec::new();
                let mut stems: Option<Vec<String>> = None;
                for (i, dir) in target.folders(folder).iter().enumerate() {
                    let result = match &stems {
                        Some(stems) => write_jpegs_as(dir, stems, &jpegs),
                        None if i == 0 => write_jpegs_numbered(dir, &pattern, &name, &jpegs),
                        None => write_jpegs_as(dir, &numbered_stems(&name, jpegs.len()), &jpegs),
                    };
                    match result {
                        Ok(paths) => {
                            if stems.is_none() {
                                stems = Some(
                                    paths
                                        .iter()
                                        .filter_map(|p| p.file_stem())
                                        .map(|s| s.to_string_lossy().into_owned())
                                        .collect(),
                                );
                            }
                            by_folder.push(paths);
                        }
                        Err(e) => {
                            self.log.warn(format!(
                                "writing the JPEG files into folder \"{}\" failed",
                                folder_name(dir)
                            ));
                            let e = outbox::Fault::folder(dir, &e);
                            failed.push(e.shown.clone());
                            faults.push(e);
                        }
                    }
                }
                let mut uploaded = Vec::new();
                let mut webdav_error = None;
                let mut in_s3 = Vec::new();
                let mut s3_error = None;
                if target.webdav || target.s3.is_some() {
                    // under the names the files have in the folder
                    let names = stems
                        .clone()
                        .unwrap_or_else(|| numbered_stems(&name, jpegs.len()));
                    let list: Vec<(&str, &[u8])> = names
                        .iter()
                        .map(String::as_str)
                        .zip(jpegs.iter().map(|f| f.as_slice()))
                        .collect();
                    if target.webdav {
                        match self.send_to_webdav(target, "jpg", &list, false).await {
                            Ok(files) => uploaded = files,
                            Err(e) => {
                                self.log
                                    .warn(format!("uploading to the WebDAV server failed: {e}"));
                                webdav_error = Some(webdav::error_message(&e));
                                faults.push(outbox::Fault::webdav(&e));
                            }
                        }
                    }
                    if let Some(place) = &target.s3 {
                        match self.send_to_s3(target, place, "jpg", &list, false).await {
                            Ok(files) => in_s3 = files,
                            Err(e) => {
                                self.log
                                    .warn(format!("uploading to the S3 storage failed: {e}"));
                                s3_error = Some(s3::error_message(&e));
                                faults.push(outbox::Fault::s3(&e));
                            }
                        }
                    }
                    // never lose the scan: into the folder instead
                    if (webdav_error.is_some() || s3_error.is_some())
                        && by_folder.is_empty()
                        && failed.is_empty()
                    {
                        match write_jpegs_numbered(folder, &pattern, &name, &jpegs) {
                            Ok(paths) => by_folder.push(paths),
                            Err(e) => failed.push(save_error(folder, &e)),
                        }
                    }
                }
                let nowhere = by_folder.is_empty() && uploaded.is_empty() && in_s3.is_empty();
                let mut error = String::new();
                if nowhere {
                    let folder_error = failed.join("; ");
                    let refused: Vec<String> = [
                        ("webdav.not_sent", &webdav_error),
                        ("s3.not_sent", &s3_error),
                    ]
                    .into_iter()
                    .filter_map(|(key, e)| e.as_ref().map(|e| tf(key, &[("error", e)])))
                    .collect();
                    error = if refused.is_empty() {
                        folder_error
                    } else {
                        tf(
                            "save.not_sent_not_saved",
                            &[
                                ("error", &refused.join(" ")),
                                ("folder_error", &folder_error),
                            ],
                        )
                    };
                }
                let mut by_folder = by_folder.into_iter();
                let files = by_folder.next().unwrap_or_default();
                let mut saved = Saved {
                    path: files.first().cloned(),
                    copies: by_folder.flatten().collect(),
                    target_errors: failed,
                    webdav: uploaded,
                    webdav_error,
                    s3: in_s3,
                    s3_error,
                    nowhere,
                    ..Saved::default()
                };
                let undelivered = (!faults.is_empty()).then(|| outbox::Undelivered {
                    ext: "jpg",
                    stems: stems.unwrap_or_else(|| numbered_stems(&name, jpegs.len())),
                    beside: self.beside(&saved, target, &faults, &texts, &shown),
                    files: jpegs,
                    pattern: nowhere.then_some(pattern),
                    created: None,
                    faults,
                    error,
                    title: name.clone(),
                    pages: order.len(),
                });
                if !nowhere {
                    self.extract(&mut saved, target, &texts, &shown);
                }
                Ok(Written {
                    saved,
                    files,
                    name,
                    text: false,
                    undelivered,
                })
            }
        }
    }

    /// Reads the saved document's `texts` (one per page) as a receipt or business card, as
    /// `target` asks, completed and corrected as the review `shown` it, and writes the receipts list's line or the contact next to the saved file;
    /// says what came of it in `saved`'s notes. A failure here never fails the save: the file is
    /// written already. Nothing happens for a PDF sent to Paperless-ngx only (no folder file).
    fn extract(
        &self,
        saved: &mut Saved,
        target: &Target,
        texts: &[Vec<TextLine>],
        shown: &review::Shown,
    ) {
        if !target.extracts() {
            return;
        }
        let Some(path) = saved.path.clone() else {
            self.log
                .info("receipt or business card not read: the document is in no folder here");
            return;
        };
        let (Some(folder), Some(file), Some(stem)) =
            (path.parent(), path.file_name(), path.file_stem())
        else {
            return;
        };
        let (file, stem) = (file.to_string_lossy(), stem.to_string_lossy());
        let lang = i18n::language();
        if target.receipt_csv {
            let r = read_receipt(texts, shown);
            let list = extract::receipts_file(lang);
            saved.extras.list = Some(folder.join(&list));
            saved.extras.row = extract::list_name(&folder.join(&list), &path);
            // which parts were found, never their text
            let found = [
                ("date", r.date.is_some()),
                ("shop", r.shop.is_some()),
                ("total", r.total.is_some()),
                ("vat", !r.vat.is_empty()),
                ("payment", r.payment.is_some()),
                ("fuel", r.fuel.is_some()),
            ]
            .iter()
            .filter(|(_, has)| *has)
            .map(|(n, _)| *n)
            .collect::<Vec<_>>()
            .join(", ");
            if r.is_empty() {
                self.log.info("receipt: nothing recognised, no line added");
                saved
                    .extract_notes
                    .push(tf("extract.receipt_empty", &[("file", &list)]));
            } else {
                let _one_at_a_time = self.receipts_lock.lock().unwrap_or_else(|p| p.into_inner());
                // a renamed document whose line could not follow yet comes first: the new line
                // must never take the place of its line
                let added = match self.update_list(&folder.join(&list)) {
                    Err((waiting, e)) if waiting.contains(&saved.extras.row) => Err(e),
                    _ => extract::add_receipt(folder, &file, &r, lang),
                };
                match added {
                    Ok(_) => {
                        self.log
                            .info(format!("receipt: line added to the list ({found})"));
                        saved
                            .extract_notes
                            .push(tf("extract.receipt_added", &[("file", &list)]));
                    }
                    Err(e) => {
                        self.log
                            .warn(format!("receipt: adding the line failed: {e}"));
                        saved.extract_notes.push(tf(
                            "extract.receipt_failed",
                            &[("file", &list), ("error", &save_error(folder, &e))],
                        ));
                    }
                }
            }
        }
        if target.card_vcard {
            let card = read_card(texts, shown);
            if card.is_empty() {
                self.log
                    .info("business card: no contact details recognised");
                saved.extract_notes.push(t("extract.card_empty"));
            } else {
                match extract::write_vcard(folder, &stem, &card) {
                    Ok(p) => {
                        self.log.info(format!(
                            "business card: contact saved ({} phones, {} e-mail addresses)",
                            card.phones.len(),
                            card.emails.len()
                        ));
                        let name = p
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        saved
                            .extract_notes
                            .push(tf("extract.card_saved", &[("file", &name)]));
                        saved.extras.vcard = Some(p);
                    }
                    Err(e) => {
                        self.log
                            .warn(format!("business card: writing the contact failed: {e}"));
                        saved.extract_notes.push(tf(
                            "extract.card_failed",
                            &[("error", &save_error(folder, &e))],
                        ));
                    }
                }
            }
        }
    }

    /// Puts the built PDF where `target` says: into `folder` (the main folder) and the other
    /// folders, each under the same name, and to Paperless-ngx (created on `date`, the document's
    /// own date when it was read), the WebDAV server and the S3 storage. A target that fails does not stop the others: the document
    /// counts as saved when one took it, and [`Saved::target_errors`]
    /// names the folders that failed. When an upload fails and no folder is a target, the PDF
    /// goes into `folder` and the reason is kept. Returns also the targets that failed, and when
    /// nothing took it ([`Saved::nowhere`]) what to say if it is not kept either.
    async fn deliver_pdf(
        &self,
        folder: &Path,
        name: &str,
        bytes: &[u8],
        target: &Target,
        date: Option<(i32, u8, u8)>,
    ) -> (Saved, Vec<outbox::Fault>, String) {
        let mut saved = Saved::default();
        let mut faults: Vec<outbox::Fault> = Vec::new();
        let mut written: Vec<PathBuf> = Vec::new();
        let folders = target.folders(folder);
        for dir in &folders {
            match write_unique(dir, name, "pdf", bytes) {
                Ok(path) => written.push(path),
                Err(e) => {
                    if folders.len() > 1 || target.sends() || target.webdav || target.s3.is_some() {
                        self.log.warn(format!(
                            "writing the PDF into folder \"{}\" failed: {e}",
                            folder_name(dir)
                        ));
                    }
                    let e = outbox::Fault::folder(dir, &e);
                    saved.target_errors.push(e.shown.clone());
                    faults.push(e);
                }
            }
        }
        // why each server that should have taken the PDF did not (for the user)
        let mut refused: Vec<String> = Vec::new();
        if target.sends() {
            match self
                .send_to_paperless(target, name, bytes, date, false)
                .await
            {
                Ok(sent) => {
                    saved.paperless_task = Some(sent.task);
                    saved.paperless_missing = sent.missing;
                    saved.paperless_not_allowed = sent.not_allowed;
                }
                Err(e) => {
                    self.log
                        .warn(format!("sending to Paperless-ngx failed: {e}"));
                    let reason = paperless::error_message(&e);
                    refused.push(tf("paperless.not_sent", &[("error", &reason)]));
                    faults.push(outbox::Fault::paperless(&e));
                    saved.paperless_error = Some(reason);
                }
            }
        }
        if target.webdav {
            match self
                .send_to_webdav(target, "pdf", &[(name, bytes)], false)
                .await
            {
                Ok(files) => saved.webdav = files,
                Err(e) => {
                    self.log
                        .warn(format!("uploading to the WebDAV server failed: {e}"));
                    let reason = webdav::error_message(&e);
                    refused.push(tf("webdav.not_sent", &[("error", &reason)]));
                    faults.push(outbox::Fault::webdav(&e));
                    saved.webdav_error = Some(reason);
                }
            }
        }
        if let Some(place) = &target.s3 {
            match self
                .send_to_s3(target, place, "pdf", &[(name, bytes)], false)
                .await
            {
                Ok(files) => saved.s3 = files,
                Err(e) => {
                    self.log
                        .warn(format!("uploading to the S3 storage failed: {e}"));
                    let reason = s3::error_message(&e);
                    refused.push(tf("s3.not_sent", &[("error", &reason)]));
                    faults.push(outbox::Fault::s3(&e));
                    saved.s3_error = Some(reason);
                }
            }
        }
        // never lose the scan: what a server did not take goes into the folder instead
        if !refused.is_empty() && folders.is_empty() {
            match write_unique(folder, name, "pdf", bytes) {
                Ok(path) => {
                    self.log.info("the PDF was saved into the folder instead");
                    written.push(path);
                }
                Err(io) => saved.target_errors.push(save_error(folder, &io)),
            }
        }
        if written.is_empty()
            && saved.paperless_task.is_none()
            && saved.webdav.is_empty()
            && saved.s3.is_empty()
        {
            saved.nowhere = true;
            let folder_error = saved.target_errors.join("; ");
            if refused.is_empty() {
                return (saved, faults, folder_error);
            }
            self.log.error("no place took the PDF");
            let error = tf(
                "save.not_sent_not_saved",
                &[
                    ("error", &refused.join(" ")),
                    ("folder_error", &folder_error),
                ],
            );
            return (saved, faults, error);
        }
        let mut written = written.into_iter();
        saved.path = written.next();
        saved.copies = written.collect();
        (saved, faults, String::new())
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

    /// Adds the document just saved to the list of recently saved ones (see
    /// [`crate::history`]): `files` written, under `title`, with `pages` pages. A failure to
    /// store the list is only logged: the document is saved. Returns its id there.
    fn remember_saved(
        &self,
        saved: &Saved,
        files: Vec<PathBuf>,
        title: String,
        pages: usize,
        target: &Target,
    ) -> Option<u64> {
        if files.is_empty()
            && saved.paperless_task.is_none()
            && saved.webdav.is_empty()
            && saved.s3.is_empty()
        {
            return None;
        }
        let entry = Entry {
            id: 0,
            time: time::OffsetDateTime::now_utc().unix_timestamp(),
            title,
            profile: target.profile.clone(),
            profile_name: target.profile_name.clone(),
            pages,
            files,
            copies: saved.copies.clone(),
            destination: target.destination(),
            paperless_task: saved.paperless_task.clone(),
            webdav: saved.webdav.first().cloned(),
            s3: saved.s3.first().cloned(),
            extras: Some(saved.extras.clone()),
            replaced: false,
        };
        Some(self.change_history(|h| h.add(entry)))
    }

    /// Changes the list of recently saved documents with `f` and stores it.
    fn store_history<R>(&self, f: impl FnOnce(&mut History) -> R) -> R {
        let mut h = self.history.lock().unwrap_or_else(|p| p.into_inner());
        let r = f(&mut h);
        if let Err(e) = h.save(&self.dirs.base) {
            self.log.warn(format!(
                "the list of recently saved documents was not stored: {e}"
            ));
        }
        r
    }

    /// Changes the list of recently saved documents with `f`, stores it and tells the
    /// listener (see [`on_history_change`](Self::on_history_change)).
    fn change_history<R>(&self, f: impl FnOnce(&mut History) -> R) -> R {
        let r = self.store_history(f);
        self.tell_history();
        r
    }

    /// Tells the listener that the list of recently saved documents changed.
    fn tell_history(&self) {
        let listener = self
            .history_listener
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        if let Some(l) = listener {
            l();
        }
    }

    /// Calls `f` whenever the list of recently saved documents changed (a document saved,
    /// renamed, moved or taken off the list).
    pub fn on_history_change(&self, f: impl Fn() + Send + Sync + 'static) {
        *self
            .history_listener
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(Arc::new(f));
    }

    /// The recently saved documents, newest first, without looking at the disk (for the tray
    /// menu).
    pub fn recent_entries(&self) -> Vec<Entry> {
        self.history
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .entries()
            .to_vec()
    }

    /// The recently saved documents for the window, newest first, each with whether its files
    /// are still there (may take a moment for a drive that is not connected).
    pub fn recent(&self) -> Vec<history::View> {
        self.recent_entries()
            .iter()
            .map(|e| history::View {
                raw: self.has_raw(e),
                ..history::view(e)
            })
            .collect()
    }

    /// The recently saved document `id`, if it is still in the list.
    pub fn recent_entry(&self, id: u64) -> Option<Entry> {
        self.history
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(id)
            .cloned()
    }

    fn recent_known(&self, id: u64) -> Result<Entry, String> {
        self.recent_entry(id).ok_or_else(|| t("recent.gone"))
    }

    /// Takes the document `id` off the list; its files stay where they are, its raw scans go.
    pub fn recent_remove(&self, id: u64) -> Result<(), String> {
        self.recent_known(id)?;
        self.change_history(|h| h.remove(id));
        self.tidy_raw_scans();
        self.log.info("recently saved: an entry taken off the list");
        Ok(())
    }

    /// Deletes the document `id`: its files and their copies on this computer go with `remove`,
    /// then it is taken off the list. What a server has stays there, and so does its line in the
    /// receipts list.
    pub fn recent_delete(
        &self,
        id: u64,
        remove: impl Fn(&Path) -> Result<(), String>,
    ) -> Result<(), String> {
        let e = self.recent_known(id)?;
        history::delete(&e, remove)?;
        self.change_history(|h| h.remove(id));
        self.tidy_raw_scans();
        self.log.info("recently saved: a document deleted");
        Ok(())
    }

    /// Renames the files of the document `id` to `name` (see [`history::rename`]); returns it
    /// as the window shows it.
    pub fn recent_rename(&self, id: u64, name: &str) -> Result<history::View, String> {
        let e = self.recent_known(id)?;
        let extras = follow::extras_of(&e);
        let files = history::rename(&e.files, name)?;
        self.change_history(|h| h.set_files(id, files, extras));
        self.log.info("recently saved: a document renamed");
        self.followed(id)
    }

    /// Moves the files of the document `id` into the folder of the profile `profile` (see
    /// [`history::move_to`]); returns it as the window shows it.
    pub fn recent_move(&self, id: u64, profile: &str) -> Result<history::View, String> {
        let e = self.recent_known(id)?;
        let folder = self
            .settings()
            .profiles
            .iter()
            .find(|p| p.id == profile)
            .map(|p| p.folder.clone())
            .ok_or_else(|| t("recent.profile_gone"))?;
        let extras = follow::extras_of(&e);
        let files = history::move_to(&e.files, &folder)?;
        self.change_history(|h| h.set_files(id, files, extras));
        self.log
            .info("recently saved: a document moved into another profile's folder");
        self.followed(id)
    }

    /// The document `id` as the window shows it, once its line in the receipts list and its
    /// contact followed; with a note about what could not.
    fn followed(&self, id: u64) -> Result<history::View, String> {
        let note = self.follow(id);
        let e = self.recent_known(id)?;
        Ok(history::View {
            note,
            ..history::view(&e)
        })
    }

    /// Pairs with the scanner: creates the identity if needed, stores a backup of the scanner's
    /// user list in `backups/`, then adds Lectoscan. The profile is written only once Lectoscan is
    /// selected on the panel; then pair again.
    pub async fn pair(&self) -> Result<PairOutcome, String> {
        let done = self.pair_now().await;
        match &done {
            Ok(o) if o.profile_written => self.log.info("paired, profile written"),
            Ok(_) => self
                .log
                .info("paired, profile waits until Lectoscan is selected"),
            Err(e) => self.log.error(format!("pairing failed: {e}")),
        }
        done
    }

    async fn pair_now(&self) -> Result<PairOutcome, String> {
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
            let mac = lectoscan_net::host::adapter_mac(ip)
                .unwrap_or_else(lectoscan_net::host::random_mac);
            let id = Identity::generate(mac);
            std::fs::create_dir_all(&self.dirs.base).map_err(|e| e.to_string())?;
            id.save_new(self.dirs.identity())
                .map_err(|e| net_error(&e))?;
            if let Ok(text) = std::fs::read_to_string(self.dirs.identity()) {
                self.log.protect_identity(&text);
            }
            id
        };
        // a new identity: the profiles get their panel IDs now
        let _ = self.store_settings(self.settings());
        let model = lectoscan_net::model_at(self.endpoint(ip), id.host_mac, self.net_model())
            .await
            .map_err(|e| net_error(&e))?;
        if model.api == Api::Https {
            return self.pair_ix2500(ip, &id, model).await;
        }
        if model.api == Api::VensNew {
            return self.pair_ix1300(ip, &id, model).await;
        }
        if model.api == Api::VensOld {
            return self.pair_ix500(ip, &id, model).await;
        }
        let wanted = panel::wanted(&self.settings(), &id.prof_id);
        let report =
            lectoscan_net::pair_with_profiles(self.endpoint(ip), &id, &wanted, self.list_backup())
                .await
                .map_err(|e| net_error(&e))?;
        if report.profile_written {
            let mut p = self.panel_state();
            p.changed = None;
            p.failed = None;
            p.unconfirmed = Some(wanted.clone());
            p.shown = Some(wanted);
        }
        if self.fixed.is_none() {
            let _ = self.set_scanner_ip(ip);
        }
        Ok(PairOutcome {
            profile_written: report.profile_written,
        })
    }

    /// Pairs with an iX2500: pins its key on first use, asks for the approval on the touch panel,
    /// registers and installs the profile that lists Lectoscan on the panel. "Profile written"
    /// means it can scan now: no other computer is selected on the panel.
    async fn pair_ix2500(
        &self,
        ip: Ipv4Addr,
        id: &Identity,
        model: &'static Model,
    ) -> Result<PairOutcome, String> {
        self.remember_model(model);
        self.log.info(format!(
            "pairing with the {}: confirm on the scanner's touch panel",
            model.name
        ));
        // pairing replaces every profile of this computer: the folders go along
        let folders = self.ix2500_folders(&self.settings(), &id.prof_id);
        let paired = lectoscan_net::ix2500::pair_with_folders(
            self.endpoint(ip),
            id,
            &self.trust(),
            &folders,
        )
        .await
            .map_err(|e| {
                if let Error::CertificateChanged { pinned, presented } = &e {
                    self.log.error(format!(
                        "the scanner's certificate changed since pairing (pinned key {pinned}, now {presented}); nothing sent"
                    ));
                }
                net_error(&e)
            })?;
        self.log.info(format!(
            "{} paired{}, key {}",
            model.name,
            if paired.approved_now {
                " (approved on the touch panel)"
            } else {
                ""
            },
            paired.spki_sha256
        ));
        {
            let mut p = self.panel_state();
            p.changed = None;
            p.failed = None;
            p.folder_error = None;
            p.shown = Some(folders);
        }
        if self.fixed.is_none() {
            let _ = self.set_scanner_ip(ip);
        }
        Ok(PairOutcome {
            profile_written: paired.selected,
        })
    }

    /// "Pairs" with an iX1300: nothing is written to it. Lectoscan uses the host ID that
    /// ScanSnap Home registered on the scanner, so the setup only checks that there is one and
    /// that nobody else holds the scanner (a reservation, released at once). Without one the
    /// error says to set the scanner up with ScanSnap Home first.
    async fn pair_ix1300(
        &self,
        ip: Ipv4Addr,
        id: &Identity,
        model: &'static Model,
    ) -> Result<PairOutcome, String> {
        self.remember_model(model);
        self.log.info(format!(
            "{}: checking the computer ScanSnap Home registered on the scanner",
            model.name
        ));
        let device = lectoscan_net::ix1300::check(self.endpoint(ip), id)
            .await
            .map_err(|e| net_error(&e))?;
        self.log.info(format!(
            "{} ready: it has a registered computer and was free{}",
            model.name,
            device.map_or_else(String::new, |d| format!(" (firmware {})", d.revision))
        ));
        if self.fixed.is_none() {
            let _ = self.set_scanner_ip(ip);
        }
        Ok(PairOutcome {
            profile_written: true,
        })
    }

    /// "Pairs" with an iX500, iX100 or iX110: one registration with its Wi-Fi password (the one
    /// entered, else the factory one) that has to succeed; it keeps the host ID that worked. A
    /// refused password makes the setup ask for it ([`scanner_password_wanted`]).
    ///
    /// [`scanner_password_wanted`]: Self::scanner_password_wanted
    async fn pair_ix500(
        &self,
        ip: Ipv4Addr,
        id: &Identity,
        model: &'static Model,
    ) -> Result<PairOutcome, String> {
        self.remember_model(model);
        self.log.info(format!(
            "pairing with the {}: registration with its Wi-Fi password",
            model.name
        ));
        let access = self.vens_access(self.scanner_password());
        match lectoscan_net::ix500::pair(self.endpoint(ip), id, model, &access).await {
            Ok(p) => {
                self.password_wanted.store(false, Ordering::SeqCst);
                self.log.info(format!(
                    "{} paired: {}",
                    model.name,
                    p.registered.describe()
                ));
                if self.fixed.is_none() {
                    let _ = self.set_scanner_ip(ip);
                }
                // nothing to select on a scanner without a panel: it can scan now
                Ok(PairOutcome {
                    profile_written: true,
                })
            }
            Err(e) => {
                if matches!(e, Error::Password { .. }) {
                    self.password_wanted.store(true, Ordering::SeqCst);
                }
                Err(net_error(&e))
            }
        }
    }

    /// Which kind of scanner the setup talks to, for its first step's text: `vens_new` (iX1300,
    /// set up with ScanSnap Home), `vens_old` (iX500, iX100, iX110: the Wi-Fi password) or
    /// `panel` (a user of its own on the touch panel; also when the scanner is not found). The
    /// model seen last answers at once; otherwise the scanner is searched.
    pub async fn setup_kind(&self) -> &'static str {
        let model = match self.net_model() {
            Some(m) => Some(m),
            None => match self.resolve().await {
                Some((ip, _)) => {
                    let mac = Identity::load(self.dirs.identity()).map_or([0; 6], |id| id.host_mac);
                    lectoscan_net::model_at(self.endpoint(ip), mac, None)
                        .await
                        .ok()
                        .filter(|m| m.api != Api::Ssnr)
                }
                None => None,
            },
        };
        match model.map(|m| m.api) {
            Some(Api::VensNew) => "vens_new",
            Some(Api::VensOld) => "vens_old",
            _ => "panel",
        }
    }

    /// Whether pairing with the scanner needs a confirmation on its touch panel (iX2500), so the
    /// setup can say so before it starts. Finds the scanner and its model; `false` when it is
    /// not found.
    pub async fn pairing_needs_panel(&self) -> bool {
        let Some((ip, _)) = self.resolve().await else {
            return false;
        };
        let mac = Identity::load(self.dirs.identity()).map_or([0; 6], |id| id.host_mac);
        match lectoscan_net::model_at(self.endpoint(ip), mac, self.net_model()).await {
            Ok(m) => {
                if m.api == Api::Https {
                    self.remember_model(m);
                }
                m.api == Api::Https
            }
            Err(_) => false,
        }
    }

    /// Whether this computer keeps a pinned key of an iX2500.
    pub fn has_pinned_key(&self) -> bool {
        self.trust().serials().is_ok_and(|s| !s.is_empty())
    }

    /// Forgets the pinned keys and approvals of every iX2500, on the user's click after the
    /// scanner was reset or replaced: the next pairing pins the key it shows then and asks for a
    /// new approval on the touch panel.
    pub async fn forget_pinned_key(&self) -> Result<(), String> {
        let mut slot = self.session.lock().await;
        if let Some(s) = slot.take() {
            let _ = tokio::time::timeout(CLOSE_LIMIT, s.close()).await;
        }
        let done = self.trust().forget_all().map_err(|e| net_error(&e))?;
        if done {
            self.log
                .info("iX2500: the pinned key and the approval were forgotten on the user's click");
        }
        Ok(())
    }

    /// Whether the scanner, when the session opened, showed this computer with the app's old
    /// name Onyxscan: the Scanner card then offers [`rename_on_panel`](Self::rename_on_panel).
    pub fn shows_old_name(&self) -> bool {
        self.old_panel_name.load(Ordering::SeqCst)
    }

    /// Shows this computer as Lectoscan on the scanner instead of the old name Onyxscan: backs up
    /// the user list and writes it with only our names changed (as pairing writes it). Only when
    /// the scanner still shows the old name; never during a scan. Only on the user's click.
    pub async fn rename_on_panel(&self) -> Result<(), String> {
        let done = self.rename_now().await;
        match &done {
            Ok(()) => self
                .log
                .info("panel: this computer is now shown as Lectoscan"),
            Err(e) => self
                .log
                .error(format!("panel: showing as Lectoscan failed: {e}")),
        }
        done
    }

    async fn rename_now(&self) -> Result<(), String> {
        if self.scanning.load(Ordering::SeqCst) {
            return Err(t("error.scan_running"));
        }
        if let Some(m) = self.model().filter(|m| m.api != Api::Ssnr) {
            return Err(net_error(&Error::NotSupported {
                model: m.name,
                what: "renaming on the panel",
            }));
        }
        let id = Identity::load(self.dirs.identity()).map_err(|e| net_error(&e))?;
        let mut slot = self.session.lock().await;
        // as pairing: no session of ours while the list is written
        if let Some(s) = slot.take() {
            let _ = tokio::time::timeout(CLOSE_LIMIT, s.close()).await;
        }
        let (ip, _) = self
            .resolve()
            .await
            .ok_or_else(|| connection_message(&Connection::NotFound))?;
        let done = lectoscan_net::rename_user(self.endpoint(ip), &id, self.list_backup()).await;
        if matches!(
            done,
            Ok(_)
                | Err(Error::UserList(
                    lectoscan_proto::users::ListError::NotOldName
                ))
        ) {
            self.old_panel_name.store(false, Ordering::SeqCst);
        }
        done.map(|_| ()).map_err(|e| net_error(&e))
    }

    /// Stores the scanner's user list in `backups/` before it is written (pairing, profiles).
    fn list_backup(&self) -> impl FnOnce(&str) -> Result<(), Error> + use<> {
        let backups = self.dirs.base.join("backups");
        move |json| {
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
        }
    }

    /// The panel's Scan button was pressed: makes the profile chosen on the panel the active one
    /// when it is one of ours (0x0200 names it only now, after the press). Otherwise, or when the
    /// scanner cannot tell, the active profile stays and the log says why. `false`: a shared
    /// folder is chosen there, which the scanner saves to by itself, so nothing is to scan here.
    async fn follow_panel(&self, session: &mut Link) -> bool {
        let s = self.settings();
        if !s.panel_profiles && s.scanner_folders.is_empty()
            || self
                .model()
                .is_some_and(|m| matches!(m.api, Api::VensOld | Api::VensNew))
        {
            // no panel at all on the iX1300, iX500, iX100 and iX110
            return true;
        }
        if self.model().is_some_and(|m| !m.panel_choice) {
            // the scanner cannot tell the profile chosen there (iX1500)
            self.log.info(format!(
                "panel: the scanner does not name the profile chosen there; scanning with the active profile ({})",
                profile_place(&s)
            ));
            return true;
        }
        let asked = if let Link::Usb(u) = session {
            // not cut short: the exchange has to be read to its end
            Ok(u.selected_profile().await)
        } else {
            let (Ok(id), Some(ip)) = (Identity::load(self.dirs.identity()), self.scanner_ip())
            else {
                return true;
            };
            tokio::time::timeout(
                PANEL_WAIT,
                lectoscan_net::selected_profile(self.endpoint(ip), &id),
            )
            .await
        };
        let fallback = |why: String| {
            self.log.warn(format!(
                "panel: {why}; scanning with the active profile ({})",
                profile_place(&s)
            ));
            true
        };
        let chosen = match asked {
            Ok(Ok(Some(p))) => p,
            Ok(Ok(None)) => return fallback("the scanner names no chosen profile".to_owned()),
            Ok(Err(e)) => return fallback(format!("asking for the chosen profile failed: {e}")),
            Err(_) => return fallback("the scanner did not name the chosen profile".to_owned()),
        };
        if let Some(ident) = self.identity_prof_id()
            && s.scanner_folders
                .iter()
                .any(|f| f.panel_id(&ident).eq_ignore_ascii_case(&chosen.prof_id))
        {
            self.log
                .info("panel: a network folder is chosen, the scanner saves by itself");
            return false;
        }
        if !s.panel_profiles {
            return true;
        }
        let ours = s
            .profiles
            .iter()
            .find(|p| !p.panel_id.is_empty() && p.panel_id.eq_ignore_ascii_case(&chosen.prof_id));
        let Some(p) = ours else {
            return fallback(
                "the profile chosen on the panel is not one of Lectoscan's".to_owned(),
            );
        };
        if p.id != s.profile
            && let Err(e) = self.select_profile(&p.id)
        {
            return fallback(format!("choosing the panel's profile failed: {e}"));
        }
        self.log.info(format!(
            "panel: scanning with the profile chosen on the panel ({})",
            profile_place(&self.settings())
        ));
        true
    }

    /// Brings the scanner's panel in line with the profiles: once after a session opened (the
    /// list read then), and when the profiles changed and then rested for a moment (several
    /// quick edits give one write). Writes only while Lectoscan is the user selected on the
    /// panel, never during a scan, and only when the panel shows something else; the user list
    /// is backed up first. With the panel switch off only the single profile "Lectoscan" is
    /// written. Call it now and then while connected (the window does it between button polls).
    pub async fn sync_panel(&self) -> PanelSync {
        if self.scanning.load(Ordering::SeqCst) {
            return PanelSync::Idle;
        }
        if self.model().is_some_and(|m| m.api == Api::Https) {
            return self.sync_panel_ix2500().await;
        }
        if self.model().is_some_and(|m| m.api != Api::Ssnr) {
            // the iX1300, iX500, iX100 and iX110 have no panel
            return PanelSync::Idle;
        }
        // cheap while nothing is to do: called between button polls
        let seen = {
            let mut p = self.panel_state();
            match p.changed {
                Some(t) if t.elapsed() < self.panel_delay => return PanelSync::Waiting,
                Some(_) => p.seen.take(),
                None => match p.seen.take() {
                    Some(list) => Some(list),
                    None => return PanelSync::Idle,
                },
            }
        };
        let Ok(id) = Identity::load(self.dirs.identity()) else {
            return PanelSync::Idle;
        };
        let mut slot = self.session.lock().await;
        if self.scanning.load(Ordering::SeqCst) {
            // a scan waits for the session: come back afterwards
            self.panel_state().seen = seen;
            return PanelSync::Idle;
        }
        let s = self.settings();
        let wanted = self.wanted_on_panel(&s, &id.prof_id);
        {
            let mut p = self.panel_state();
            p.changed = None;
            if p.failed.as_ref() == Some(&wanted) {
                return PanelSync::Idle;
            }
            if seen.is_none() && p.shown.as_ref() == Some(&wanted) {
                return PanelSync::InSync;
            }
        }
        let Some(ip) = self.scanner_ip() else {
            return PanelSync::Idle;
        };
        let list = match seen {
            Some(list) => list,
            None => match read_list_within(self.endpoint(ip), &id).await {
                Ok(list) => list,
                Err(e) => {
                    self.log
                        .warn(format!("panel: reading the user list failed: {e}"));
                    return PanelSync::Failed(e);
                }
            },
        };
        if !panel::selected(&list, &id.host_id_hex()) {
            self.log.info(
                "panel: profiles not written, Lectoscan is not the user selected on the panel",
            );
            return PanelSync::NotSelected;
        }
        if panel::shows(&list, &wanted, &id.prof_id, s.panel_profiles) {
            let mut p = self.panel_state();
            p.unconfirmed = None;
            p.folder_error = None;
            p.shown = Some(wanted);
            return PanelSync::InSync;
        }
        {
            let mut p = self.panel_state();
            if p.unconfirmed.as_ref() == Some(&wanted) {
                let why = "the scanner accepted the profiles but does not show them; not trying again until they change";
                self.log.warn(format!("panel: {why}"));
                p.unconfirmed = None;
                p.shown = None;
                for w in &wanted {
                    let Some(f) = &w.folder else { continue };
                    let entry = list["profiles"]
                        .as_array()
                        .and_then(|l| l.iter().find(|h| h["prof_id"] == w.prof_id.as_str()));
                    let what = match entry.map(|h| f.differs(h)) {
                        None => "is not there".to_owned(),
                        Some(d) if d.is_empty() => continue,
                        Some(d) => format!("has another {}", d.join(", ")),
                    };
                    self.log
                        .warn(format!("panel: the entry of a network folder {what}"));
                    p.folder_error = Some(t("scanfolder.not_taken"));
                }
                p.failed = Some(wanted);
                return PanelSync::Failed(why.into());
            }
        }
        // as pairing: no session of ours while the list is written
        if let Some(open) = slot.take() {
            let _ = tokio::time::timeout(CLOSE_LIMIT, open.close()).await;
        }
        let written =
            lectoscan_net::write_profiles(self.endpoint(ip), &id, &wanted, self.list_backup())
                .await;
        let mut p = self.panel_state();
        match written {
            Ok(_) => {
                self.profile_missing.store(false, Ordering::SeqCst);
                self.log.info(format!(
                    "panel: {} profiles written to the panel",
                    wanted.len()
                ));
                p.failed = None;
                p.folder_error = None;
                p.unconfirmed = Some(wanted.clone());
                p.shown = Some(wanted);
                PanelSync::Written
            }
            Err(Error::NotSelected) => {
                self.log.info(
                    "panel: profiles not written, Lectoscan is not the user selected on the panel",
                );
                PanelSync::NotSelected
            }
            Err(e) => {
                self.log
                    .error(format!("panel: writing the profiles failed: {e}"));
                p.failed = Some(wanted);
                if let Error::FolderRefused(_) = e {
                    p.folder_error = Some(net_error(&e));
                }
                PanelSync::Failed(e.to_string())
            }
        }
    }

    /// The shared folders the iX2500 should save to by itself: those of
    /// [`wanted_on_panel`](Self::wanted_on_panel) with a folder. The app's other profiles are not
    /// put on its panel yet; Lectoscan stands there with the one profile pairing installed.
    fn ix2500_folders(&self, s: &Settings, ident: &str) -> Vec<PanelProfile> {
        self.wanted_on_panel(s, ident)
            .into_iter()
            .filter(|p| p.folder.is_some())
            .collect()
    }

    /// [`sync_panel`](Self::sync_panel) for the iX2500: compares the shared folders with the
    /// scanner's once after the start and whenever they changed, and writes them when they
    /// differ, also when none are left. The scanner replaces all profiles of this computer at
    /// once, so this computer's own profile is written with them.
    async fn sync_panel_ix2500(&self) -> PanelSync {
        let Ok(id) = Identity::load(self.dirs.identity()) else {
            return PanelSync::Idle;
        };
        let folders = self.ix2500_folders(&self.settings(), &id.prof_id);
        {
            let p = self.panel_state();
            match p.changed {
                Some(t) if t.elapsed() < self.panel_delay => return PanelSync::Waiting,
                Some(_) => {}
                None if p.shown.as_ref() == Some(&folders) => {
                    return if folders.is_empty() {
                        PanelSync::Idle
                    } else {
                        PanelSync::InSync
                    };
                }
                None if p.failed.as_ref() == Some(&folders) => return PanelSync::Idle,
                // not compared since the start: the scanner may hold folders deleted meanwhile
                None => {}
            }
        }
        let Some(ip) = self.scanner_ip() else {
            return PanelSync::Idle;
        };
        let mut slot = self.session.lock().await;
        if self.scanning.load(Ordering::SeqCst) {
            // a scan waits for the session: the change stays and is written afterwards
            return PanelSync::Idle;
        }
        self.panel_state().changed = None;
        // as pairing: no session of ours while the profiles are written
        if let Some(open) = slot.take() {
            let _ = tokio::time::timeout(CLOSE_LIMIT, open.close()).await;
        }
        let written =
            lectoscan_net::ix2500::write_folders(self.endpoint(ip), &id, &self.trust(), &folders)
                .await;
        let mut p = self.panel_state();
        match written {
            Ok(true) => {
                self.log.info(format!(
                    "panel: {} network folders written to the iX2500",
                    folders.len()
                ));
                p.failed = None;
                p.folder_error = None;
                p.shown = Some(folders);
                PanelSync::Written
            }
            Ok(false) => {
                p.failed = None;
                p.folder_error = None;
                let any = !folders.is_empty();
                p.shown = Some(folders);
                if any {
                    PanelSync::InSync
                } else {
                    PanelSync::Idle
                }
            }
            Err(e) => {
                self.log
                    .error(format!("panel: writing the network folders failed: {e}"));
                if !folders.is_empty() {
                    p.folder_error = Some(net_error(&e));
                }
                p.failed = Some(folders);
                PanelSync::Failed(e.to_string())
            }
        }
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

    fn read_contents(&self, from: &Path) -> Result<backup::Contents, String> {
        let text = std::fs::read_to_string(from).map_err(|e| {
            tf(
                "backup.unreadable",
                &[
                    ("path", &from.display().to_string()),
                    ("error", &e.to_string()),
                ],
            )
        })?;
        let mut c = backup::parse(&text)?;
        if let Some(s) = &mut c.settings {
            // it has no password: only the user switches it on, on each computer
            s.airscan.on = false;
            // whether raw scans are kept is this computer's choice: switching it off deletes them
            let own = self.settings();
            s.raw_keep = own.raw_keep;
            s.raw_days = own.raw_days;
            s.raw_limit_mb = own.raw_limit_mb;
        }
        Ok(c)
    }

    fn identity_plan(&self, c: &backup::Contents) -> (IdentityPlan, Option<(Identity, Identity)>) {
        let Some(id) = &c.identity else {
            return (IdentityPlan::None, None);
        };
        if !self.has_identity() {
            return (IdentityPlan::Take, None);
        }
        match Identity::load(self.dirs.identity()) {
            Ok(mine) if mine == *id => (IdentityPlan::Same, None),
            Ok(mine) if c.kind == "sicherung" => (IdentityPlan::Kept, Some((mine, id.clone()))),
            _ => (IdentityPlan::Kept, None),
        }
    }

    /// Reads a backup (or a plain identity file) and tells what importing it would do.
    pub fn read_backup(&self, from: &Path) -> Result<BackupInfo, String> {
        let c = self.read_contents(from)?;
        let settings_differ = c.settings.as_ref().is_some_and(|s| *s != self.settings());
        let (identity, preview) = self.identity_plan(&c);
        let can_replace_identity = preview.is_some();
        *self
            .identity_preview
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = preview;
        Ok(BackupInfo {
            kind: c.kind,
            identity,
            can_replace_identity,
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
        self.apply_backup(from, replace_settings, false)
    }

    /// The user explicitly chose the other identity in the preview. Keep the session locked
    /// through the change so the next connection registers with the new identity.
    pub async fn import_backup_replacing_identity(
        &self,
        from: &Path,
        replace_settings: bool,
    ) -> Result<ImportOutcome, String> {
        if self.is_scanning() {
            return Err(t("error.scan_running"));
        }
        let mut slot = self.session.lock().await;
        if let Some(session) = slot.take() {
            let _ = tokio::time::timeout(CLOSE_LIMIT, session.close()).await;
        }
        self.apply_backup(from, replace_settings, true)
    }

    fn apply_backup(
        &self,
        from: &Path,
        replace_settings: bool,
        replace_identity: bool,
    ) -> Result<ImportOutcome, String> {
        let c = self.read_contents(from)?;
        let (mut plan, pair) = self.identity_plan(&c);
        if c.kind == "kennung" && plan != IdentityPlan::Take {
            return Err(t("backup.identity_exists"));
        }
        let settings = c.settings.filter(|_| replace_settings);
        if let Some(s) = &settings {
            check_settings(s)?;
        }
        if replace_identity {
            let mut preview = self
                .identity_preview
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            let Some((mine, incoming)) = pair.as_ref().filter(|_| *preview == pair) else {
                return Err(t("backup.identity_changed"));
            };
            self.replace_identity(mine, incoming)?;
            *preview = None;
            // As on startup, the panel IDs must belong to the active identity. Leave
            // the settings file alone unless the user also asked to import settings.
            let mut current = self.settings.lock().unwrap_or_else(|p| p.into_inner());
            panel::assign_ids(&mut current.profiles, &incoming.prof_id);
            drop(current);
            *self.panel_state() = PanelState::default();
            self.profile_missing.store(false, Ordering::SeqCst);
            self.old_panel_name.store(false, Ordering::SeqCst);
            plan = IdentityPlan::Replaced;
        }
        if let (IdentityPlan::Take, Some(id)) = (plan, &c.identity) {
            std::fs::create_dir_all(&self.dirs.base).map_err(|e| e.to_string())?;
            id.save_new(self.dirs.identity())
                .map_err(|e| net_error(&e))?;
            if let Ok(text) = std::fs::read_to_string(self.dirs.identity()) {
                self.log.protect_identity(&text);
            }
        }
        // The identity is already in use even if a later file cannot be saved.
        let report = |error: String| {
            if plan == IdentityPlan::Replaced {
                format!("{}. {error}", t("restore.done_id_replaced"))
            } else {
                error
            }
        };
        let settings_replaced = settings.is_some();
        if let Some(s) = settings {
            self.set_settings(s).map_err(report)?;
        }
        let scanner = c
            .scanner
            .filter(|_| replace_settings || self.remembered_ip().is_none());
        if let Some(ip) = scanner {
            self.set_scanner_ip(ip).map_err(report)?;
        }
        Ok(ImportOutcome {
            identity: plan,
            settings_replaced,
            scanner_set: scanner.is_some(),
        })
    }

    /// Stage the new file without clobbering anything. Keep the exact old bytes, including
    /// fields unknown to this version, before the single rename that commits the change.
    fn replace_identity(&self, mine: &Identity, incoming: &Identity) -> Result<(), String> {
        let path = self.dirs.identity();
        let tmp = path.with_extension("json.tmp");
        let failed = |e: std::io::Error| tf("backup.identity_failed", &[("error", &e.to_string())]);
        let original = std::fs::read(&path).map_err(failed)?;
        if Identity::load(&path).as_ref().ok() != Some(mine) {
            return Err(t("backup.identity_changed"));
        }
        incoming.save_new(&tmp).map_err(|e| net_error(&e))?;
        let result = (|| {
            let staged = std::fs::read_to_string(&tmp).map_err(failed)?;
            self.log.protect_identity(&staged);
            write_unique(&self.dirs.base, "identity-old", "json", &original).map_err(failed)?;
            if std::fs::read(&path).map_err(failed)? != original {
                return Err(t("backup.identity_changed"));
            }
            std::fs::rename(&tmp, &path).map_err(failed)
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(tmp);
        }
        result
    }

    /// The diagnostics file's text for a bug report: version, system, language, scanner, the
    /// connection, settings without folders and identity, and the redacted log (see
    /// [`crate::diag`]).
    pub fn diagnostics(&self, env: &Environment) -> String {
        let s = self.settings();
        let device = self
            .device
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        let on = |b: bool| if b { "on" } else { "off" };
        let yes = |b: bool| if b { "yes" } else { "no" };
        let head = [
            ("Lectoscan", env!("CARGO_PKG_VERSION").to_owned()),
            ("System", env.os.clone()),
            (
                "Web view",
                env.webview.clone().unwrap_or_else(|| "unknown".to_owned()),
            ),
            (
                "Language",
                format!(
                    "{} (setting: {})",
                    i18n::language().code(),
                    match s.language {
                        crate::settings::Language::Auto => "as the system",
                        crate::settings::Language::De => "de",
                        crate::settings::Language::En => "en",
                        crate::settings::Language::Fr => "fr",
                        crate::settings::Language::Es => "es",
                        crate::settings::Language::It => "it",
                    }
                ),
            ),
            (
                "Scanner",
                match &device {
                    Some(d) => format!("{} {}, firmware {}", d.vendor, d.product, d.revision),
                    None => "not known (no connection since the start)".to_owned(),
                },
            ),
            (
                "Scanner model",
                match self.model() {
                    Some(m) => format!(
                        "{} ({}{}, {})",
                        m.name,
                        m.dialect.name(),
                        match m.api {
                            Api::Ssnr => "",
                            Api::Https => " search, HTTPS API with a pinned key",
                            Api::VensNew => {
                                ", reserved with the host ID ScanSnap Home registered"
                            }
                            Api::VensOld => {
                                ", older layout: registration with the Wi-Fi password, no panel"
                            }
                            Api::Usb => " over Wi-Fi, now on USB",
                            Api::Other => " not used, another maker's",
                        },
                        if m.tested {
                            "tested on a real device"
                        } else {
                            "support new, not tested on a real device yet"
                        }
                    ),
                    None => "not known yet".to_owned(),
                },
            ),
            (
                "Page counters",
                match self.counters() {
                    Some(c) => format!(
                        "total {}, second {}, third {}",
                        c.total, c.counter_b, c.counter_c
                    ),
                    None => "not read".to_owned(),
                },
            ),
            ("Paired", yes(self.has_identity()).to_owned()),
            (
                "Connection",
                match self.last_connection() {
                    Some(c) => connection_log(&c),
                    None => "not tried yet".to_owned(),
                },
            ),
            (
                "Scan running",
                yes(self.scanning.load(Ordering::SeqCst)).to_owned(),
            ),
            ("Pages held", self.held_pages().to_string()),
            // how many, never which
            (
                "Recently saved",
                self.history
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .entries()
                    .len()
                    .to_string(),
            ),
            ("Not sent yet", self.unsent_counts()),
        ];
        let mut settings = vec![
            format!(
                "Scan button: {}",
                match s.after_button {
                    crate::settings::AfterButton::SmallWindow => "small window",
                    crate::settings::AfterButton::SaveDirectly => "save at once",
                    crate::settings::AfterButton::MainWindow => "main window",
                }
            ),
            format!("Autostart: {}", on(s.autostart)),
            format!("Look for updates: {}", on(s.update_check)),
            format!("Profiles on the scanner's panel: {}", on(s.panel_profiles)),
            format!("AirScan: {}", on(s.airscan.on)),
            format!(
                "Scanner address set: {}",
                yes(self.remembered_ip().is_some())
            ),
            format!(
                "Profiles: {}, active: {}",
                s.profiles.len(),
                profile_place(&s)
            ),
        ];
        for (i, p) in s.profiles.iter().enumerate() {
            let mut line = format!(
                "  {}: {} dpi, {}, {}, {}, text recognition {}, drop blank pages {}, turn {}, crop {}, to {}",
                // the password, the token and Paperless-ngx's address never appear anywhere
                i + 1,
                p.dpi,
                p.color.log_name(),
                if p.duplex { "both sides" } else { "front only" },
                match (p.format, p.pdf_protection) {
                    (Format::Pdf, PdfProtection::Archive) => "PDF/A",
                    (Format::Pdf, PdfProtection::Password) => "PDF with password",
                    (Format::Jpeg, _) => "JPEG",
                },
                on(p.ocr),
                on(p.drop_blank),
                on(p.auto_rotate),
                on(p.crop),
                match (p.sends_to_paperless(), p.destination) {
                    (false, _) | (_, Destination::Folder) => "the folder".to_owned(),
                    (true, d) => format!(
                        "{}Paperless-ngx{}",
                        if d == Destination::Both {
                            "the folder and "
                        } else {
                            ""
                        },
                        if paperless::is_plain_http(&p.paperless_url) {
                            " (plain http)"
                        } else {
                            ""
                        }
                    ),
                },
            );
            if p.sends_to_webdav() {
                line.push_str(if p.target_folders().is_empty() {
                    " (kept there only when uploading fails) and WebDAV"
                } else {
                    " and WebDAV"
                });
                if webdav::is_plain_http(&p.webdav_url) {
                    line.push_str(" (plain http)");
                }
            }
            if p.sends_to_s3() {
                line.push_str(if p.target_folders().is_empty() {
                    " (kept there only when uploading fails) and S3"
                } else {
                    " and S3"
                });
                if s3::is_plain_http(&p.s3) {
                    line.push_str(" (plain http)");
                }
            }
            // several folders by count only: their names stay out
            let folders = p.target_folders().len();
            if folders > 1 {
                line.push_str(&format!(" ({folders} folders)"));
            }
            if p.ask_targets && !p.automatic {
                line.push_str(", asks where to save after the scan");
            }
            line.push_str(if p.automatic {
                ", automatic: each document with the profile for its kind"
            } else {
                match p.uses() {
                    UseFor::Documents => ", for documents",
                    UseFor::Receipts => ", for receipts",
                    UseFor::Cards => ", for business cards",
                    UseFor::Photos => ", for photos",
                    UseFor::Nothing => "",
                }
            });
            settings.push(line);
        }
        let tells = self.tells.lock().unwrap_or_else(|p| p.into_inner()).clone();
        let mut sections = vec![("Settings", settings)];
        if s.sane.is_some() && !tells.is_empty() {
            sections.insert(0, ("What the scanner says about itself", tells));
        }
        diag::report(&self.log, &head, &sections)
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

/// The scanner's user list (read only); `None` if it cannot be read.
async fn read_list(ep: Endpoint, id: &Identity) -> Option<serde_json::Value> {
    read_list_within(ep, id).await.ok()
}

/// The scanner's user list (read only), at most [`LIST_WAIT`]; the error in English for the log.
async fn read_list_within(ep: Endpoint, id: &Identity) -> Result<serde_json::Value, String> {
    let text = tokio::time::timeout(LIST_WAIT, lectoscan_net::read_users(ep, id))
        .await
        .map_err(|_| "no answer".to_owned())?
        .map_err(|e| e.to_string())?;
    serde_json::from_str(&text).map_err(|e| format!("not JSON: {e}"))
}

/// `list` (as 0x0100 returns it) selects `host_hex` and holds no profile for it.
fn selected_without_profile(list: &serde_json::Value, host_hex: &str) -> bool {
    let selected = lectoscan_proto::users::selected_host(list)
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
    if !s.profiles.is_empty() && s.profiles.iter().all(|p| p.automatic) {
        // the automatic profile saves with the others
        return Err(t("profiles.last_normal"));
    }
    if let Some(bad) = s
        .ocr_languages
        .iter()
        .find(|l| !lectoscan_doc::ocr::valid_language_tag(l))
    {
        return Err(tf("error.ocr_language", &[("language", bad)]));
    }
    if crate::hotkey::normalize(&s.scan_hotkey_keys).is_none() {
        return Err(tf("error.hotkey", &[("keys", &s.scan_hotkey_keys)]));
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
        Note::GrayUnverified => text(lang, "import.note.gray_unverified"),
        Note::BlackWhiteUnverified => text(lang, "import.note.black_white_unverified"),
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

/// Writes one JPEG per page of `files` into `folder` under `name`: when the name comes from the
/// pattern (`pattern` as filled for the document) with `{nr}`, each page takes the next free
/// number (like ScanSnap Home); else `name` with `_01`, `_02` … (see [`numbered_stems`]).
fn write_jpegs_numbered(
    folder: &Path,
    pattern: &str,
    name: &str,
    files: &[Vec<u8>],
) -> std::io::Result<Vec<PathBuf>> {
    let numbered = (files.len() > 1)
        .then(|| NumberedName::parse(pattern, name))
        .flatten();
    let Some(numbered) = numbered else {
        return write_jpegs_as(folder, &numbered_stems(name, files.len()), files);
    };
    let mut written: Vec<PathBuf> = Vec::new();
    let mut nr = numbered.number();
    for bytes in files {
        let path = loop {
            if nr >= numbered.number().saturating_add(10_000) {
                return Err(std::io::Error::other(t("error.too_many_files")));
            }
            let stem = numbered.with(nr);
            nr += 1;
            if let Some(path) = write_new(folder, &stem, "jpg", bytes)? {
                break path;
            }
        };
        written.push(path);
    }
    Ok(written)
}

/// Writes one JPEG per page of `files` into `folder` under `stems` (one each; never over a file,
/// see [`write_unique`]).
fn write_jpegs_as(
    folder: &Path,
    stems: &[String],
    files: &[Vec<u8>],
) -> std::io::Result<Vec<PathBuf>> {
    stems
        .iter()
        .zip(files)
        .map(|(stem, bytes)| write_unique(folder, stem, "jpg", bytes))
        .collect()
}

/// Whether `e` says that the server of a network folder does not answer.
fn server_gone(e: &std::io::Error) -> bool {
    use std::io::ErrorKind;
    // EHOSTDOWN, which has no kind of its own (the number means a full disk on Windows)
    let down = if cfg!(target_os = "linux") {
        Some(112)
    } else if cfg!(target_os = "macos") {
        Some(64)
    } else {
        None
    };
    matches!(
        e.kind(),
        ErrorKind::HostUnreachable
            | ErrorKind::NetworkUnreachable
            | ErrorKind::NetworkDown
            | ErrorKind::NotConnected
            | ErrorKind::TimedOut
            | ErrorKind::StaleNetworkFileHandle
    ) || down.is_some() && e.raw_os_error() == down
}

/// A plain message for a failed save into `folder`.
pub(crate) fn save_error(folder: &Path, e: &std::io::Error) -> String {
    use std::io::ErrorKind;
    let f = folder.display().to_string();
    let f = f.as_str();
    match e.kind() {
        ErrorKind::NotFound => tf("error.folder_unreachable", &[("folder", f)]),
        _ if server_gone(e) => tf("error.folder_unreachable", &[("folder", f)]),
        ErrorKind::PermissionDenied => tf("error.folder_no_rights", &[("folder", f)]),
        // 183 ERROR_ALREADY_EXISTS / 267 ERROR_DIRECTORY: a file is in the way of the folder
        _ if matches!(e.raw_os_error(), Some(183 | 267))
            || matches!(
                e.kind(),
                ErrorKind::NotADirectory | ErrorKind::AlreadyExists
            ) =>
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

/// The receipt on `texts` (one per page), with the date, shop and total as the review `shown` it.
fn read_receipt(texts: &[Vec<TextLine>], shown: &review::Shown) -> lectoscan_doc::receipt::Receipt {
    let t = now_local();
    let mut r = lectoscan_doc::receipt::read(texts, (t.year(), t.month().into(), t.day()));
    shown.receipt(&mut r);
    r
}

/// The business card on `texts`, as the review `shown` it.
fn read_card(texts: &[Vec<TextLine>], shown: &review::Shown) -> lectoscan_doc::card::Card {
    let mut card = lectoscan_doc::card::read(texts);
    shown.card(&mut card);
    card
}

/// The PDF password stored in `store` for the profile `id` (named `name`), or why there is none.
fn stored_password(store: &dyn SecretStore, id: &str, name: &str) -> Result<String, String> {
    match store.get(Kind::PdfPassword, id) {
        Ok(Some(pw)) if !pw.is_empty() => Ok(pw),
        Ok(_) => Err(tf("error.pdf_password_missing", &[("profile", name)])),
        Err(e) => Err(tf("error.password_store", &[("error", &e)])),
    }
}

/// `t` for the PDF's metadata.
fn pdf_date(t: time::OffsetDateTime) -> PdfDate {
    PdfDate {
        year: u16::try_from(t.year()).unwrap_or(0),
        month: t.month().into(),
        day: t.day(),
        hour: t.hour(),
        minute: t.minute(),
        second: t.second(),
        offset_minutes: t.offset().whole_minutes(),
    }
}

/// The metadata of a PDF named `name` (without extension) of `pages`, saved with `target`:
/// created when the first of them was scanned, written now, by Lectoscan. With the profile's
/// metadata on, also what the document says about itself (`doc`): the title `{type} {sender}`
/// when both are known (else the file name), the sender as author, the subject line as subject,
/// and as keywords the kind, the profile's name and the document's date (else the scan date).
/// Title, times and program only: no data read from the document.
fn plain_pdf_meta(name: &str, pages: &[(StoredPage, u16)]) -> PdfMeta {
    let now = now_local();
    let scanned = pages.iter().map(|(p, _)| p.scanned).min().unwrap_or(now);
    let version = env!("CARGO_PKG_VERSION");
    let dpi = pages.first().map_or(0, |(p, _)| p.dpi);
    // each scanner the pages came from, once
    let mut made_with: Vec<String> = Vec::new();
    for name in pages.iter().filter_map(|(p, _)| p.scanner).map(|m| m.name) {
        if !made_with.iter().any(|n| n == name) {
            made_with.push(name.to_owned());
        }
    }
    made_with.push(format!("{dpi} dpi"));
    PdfMeta {
        title: name.to_owned(),
        created: pdf_date(scanned),
        modified: Some(pdf_date(now)),
        creator: format!("Lectoscan {version} ({})", made_with.join(", ")),
        producer: format!("Lectoscan {version}"),
        ..PdfMeta::default()
    }
}

fn pdf_meta(name: &str, pages: &[(StoredPage, u16)], doc: &DocParts, target: &Target) -> PdfMeta {
    let plain = plain_pdf_meta(name, pages);
    if !target.metadata {
        return plain;
    }
    let scanned = pages
        .iter()
        .map(|(p, _)| p.scanned)
        .min()
        .unwrap_or_else(now_local);
    let title = match (&doc.doc_type, &doc.sender) {
        (Some(kind), Some(sender)) => format!("{kind} {sender}"),
        _ => name.to_owned(),
    };
    let (y, m, d) = doc
        .date
        .unwrap_or((scanned.year(), scanned.month().into(), scanned.day()));
    let keywords = [
        doc.doc_type.clone(),
        Some(target.profile_name.clone()),
        Some(format!("{y:04}-{m:02}-{d:02}")),
    ]
    .into_iter()
    .flatten()
    .filter(|k| !k.trim().is_empty())
    .collect();
    PdfMeta {
        title,
        author: doc.sender.clone().unwrap_or_default(),
        subject: doc.subject.clone().unwrap_or_default(),
        keywords,
        doc_date: doc.date,
        ..plain
    }
}

/// The PDF of `pages` (page, clockwise turn): PDF/A-2u, or encrypted with `password`. With `ocr`
/// each page's text is read first, several pages side by side, for the text layer; with
/// `keep_text` too, and returned (empty otherwise) for reading receipts and business cards, with
/// how the reading went. The pages go in as `compression` says (see [`encode_pages`]).
fn build_pdf(
    pages: &[(StoredPage, u16)],
    ocr: bool,
    keep_text: bool,
    compression: Compression,
    meta: &PdfMeta,
    password: Option<&str>,
    log: &Log,
) -> Result<BuiltPdf, String> {
    let (texts, run) = if ocr || keep_text {
        read_texts(pages, log)
    } else {
        (vec![Vec::new(); pages.len()], TextRun::default())
    };
    let encoded = encode_pages(pages, compression, log);
    let none = Vec::new();
    let pdf_pages: Vec<PdfPage> = pages
        .iter()
        .zip(&texts)
        .zip(&encoded)
        .map(|(((p, rotate), text), enc)| PdfPage {
            jpeg: match enc {
                Encoded::Jpeg(j) => j,
                _ => &p.jpeg,
            },
            ccitt: p.ccitt.as_deref(),
            mrc: match enc {
                Encoded::Mrc(m) => Some(m),
                _ => None,
            },
            width: p.width,
            height: p.height,
            dpi: p.dpi,
            rotate: *rotate,
            text: if ocr { text } else { &none },
        })
        .collect();
    let protection = match password {
        Some(pw) => Protection::Password(pw),
        None => Protection::Archive,
    };
    let bytes = write_pdf_with(&pdf_pages, meta, protection)
        .map_err(|e| tf("error.pdf_failed", &[("error", &e.to_string())]))?;
    Ok((bytes, if keep_text { texts } else { Vec::new() }, run))
}

/// How each page goes into the PDF with `compression` (see `lectoscan_doc::mrc`), several pages
/// side by side; a page that cannot be encoded goes in as it is (`log` says why). With the
/// normal size and no high compression nothing is decoded.
fn encode_pages(pages: &[(StoredPage, u16)], compression: Compression, log: &Log) -> Vec<Encoded> {
    if compression == Compression::default() {
        return vec![Encoded::Keep; pages.len()];
    }
    let started = std::time::Instant::now();
    let threads = std::thread::available_parallelism()
        .map_or(1, |n| n.get())
        .clamp(1, 4);
    let mut out = Vec::with_capacity(pages.len());
    for batch in pages.chunks(threads) {
        std::thread::scope(|scope| {
            let jobs: Vec<_> = batch
                .iter()
                .map(|(p, _)| {
                    scope.spawn(move || {
                        lectoscan_doc::mrc::encode(&p.jpeg, p.ccitt.is_some(), p.dpi, compression)
                    })
                })
                .collect();
            for job in jobs {
                let page = out.len() + 1;
                out.push(match job.join() {
                    Ok(Ok(e)) => e,
                    Ok(Err(e)) => {
                        log.warn(format!("compression, page {page}: {e}"));
                        Encoded::Keep
                    }
                    Err(_) => {
                        log.error(format!("compression crashed on page {page}"));
                        Encoded::Keep
                    }
                });
            }
        });
    }
    let before: usize = pages.iter().map(|(p, _)| p.jpeg.len()).sum();
    let after: usize = pages
        .iter()
        .zip(&out)
        .map(|((p, _), e)| match e {
            Encoded::Keep => p.ccitt.as_ref().map_or(p.jpeg.len(), |c| c.len()),
            Encoded::Jpeg(j) => j.len(),
            Encoded::Mrc(m) => m.len(),
        })
        .sum();
    let layered = out.iter().filter(|e| matches!(e, Encoded::Mrc(_))).count();
    log.info(format!(
        "compression: {layered} of {} pages as layers, images {} kB (pages {} kB), {:.1} s",
        pages.len(),
        after / 1000,
        before / 1000,
        started.elapsed().as_secs_f64()
    ));
    out
}

/// `p` prepared from the page as scanned with `opt` (its own resolution; with the user's frame
/// when it was cut by hand), when it was prepared otherwise; else as it is. When that fails it
/// stays as it is.
fn prepare_again(p: StoredPage, opt: lectoscan_doc::page::Options) -> StoredPage {
    let Some(raw) = &p.raw else {
        return p;
    };
    let opt = lectoscan_doc::page::Options { dpi: p.dpi, ..opt };
    let wanted = match raw.frame {
        Some(_) => lectoscan_doc::page::by_hand(opt),
        None => opt,
    };
    if raw.made_with == wanted {
        return p;
    }
    let done = match &raw.frame {
        Some(frame) => lectoscan_doc::page::prepare_framed(&raw.jpeg, frame, opt),
        None => lectoscan_doc::page::prepare(&raw.jpeg, opt),
    };
    let Ok(done) = done else {
        return p;
    };
    StoredPage {
        jpeg: done.jpeg.map_or_else(|| raw.jpeg.clone(), Into::into),
        ccitt: done.ccitt.map(Into::into),
        width: done.width,
        height: done.height,
        ..p
    }
}

/// Each page as a JPEG turned upright (unturned pages are written as scanned), with its
/// resolution.
fn build_jpegs(pages: &[(StoredPage, u16)]) -> Result<Vec<Vec<u8>>, String> {
    pages
        .iter()
        .map(|(p, turn)| {
            let mut jpeg = lectoscan_doc::page::turned_jpeg(&p.jpeg, *turn)
                .map_err(|e| tf("error.jpeg_failed", &[("error", &e.to_string())]))?;
            lectoscan_doc::page::mark_dpi(&mut jpeg, p.dpi);
            Ok(jpeg)
        })
        .collect()
}

/// The log's warning when a PDF should get text but nothing can read it (see
/// [`Core::note_text_run`]).
#[cfg(windows)]
const OCR_MISSING: &str = "text recognition is not available: no Windows text recognition \
     language is installed (Settings, Time & language, Language & region); PDFs are saved \
     without text";
#[cfg(target_os = "macos")]
const OCR_MISSING: &str = "text recognition is not available: macOS' text recognition (Vision) \
     reads no language on this Mac; PDFs are saved without text";
#[cfg(not(any(windows, target_os = "macos")))]
const OCR_MISSING: &str = "text recognition is not available: install Tesseract with a \
     language (such as tesseract-ocr-deu or tesseract-ocr-eng), it is used from the next scan \
     on; PDFs are saved without text until then";

/// A PDF's bytes, the text of its pages and how reading them went (see [`build_pdf`]).
type BuiltPdf = (Vec<u8>, Vec<Vec<TextLine>>, TextRun);

/// How the text recognition of a document went (see [`read_texts`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct TextRun {
    /// Pages whose text was read (a page without text counts: it was read).
    read: usize,
    /// Pages left unread because there is no text recognition (no Tesseract, no language).
    missing: usize,
}

/// The text of each page as turned for the PDF, one thread per processor core (at most four:
/// each reading holds the decoded page), and how many were read. A page that cannot be read has
/// no text; `log` says why.
fn read_texts(pages: &[(StoredPage, u16)], log: &Log) -> (Vec<Vec<TextLine>>, TextRun) {
    let threads = std::thread::available_parallelism()
        .map_or(1, |n| n.get())
        .clamp(1, 4);
    let mut out = Vec::with_capacity(pages.len());
    let mut run = TextRun::default();
    for batch in pages.chunks(threads) {
        std::thread::scope(|scope| {
            let jobs: Vec<_> = batch
                .iter()
                .map(|(p, rotate)| {
                    scope.spawn(move || {
                        // the document may be read in another language (see `Core::read_again`)
                        lectoscan_doc::ocr::with_languages(p.review.ocr_langs.as_deref(), || {
                            lectoscan_doc::read_text(&p.jpeg, *rotate, p.dpi)
                        })
                    })
                })
                .collect();
            for job in jobs {
                let page = out.len() + 1;
                let text = match job.join() {
                    Ok(Ok(Some(text))) => {
                        run.read += 1;
                        Some(text)
                    }
                    Ok(Ok(None)) => {
                        run.missing += 1;
                        None
                    }
                    Ok(Err(e)) => {
                        log.warn(format!("text recognition, page {page}: {e}"));
                        None
                    }
                    Err(_) => {
                        log.error(format!("text recognition crashed on page {page}"));
                        None
                    }
                };
                out.push(text.unwrap_or_default());
            }
        });
    }
    if let Some(e) = lectoscan_doc::ocr::stood_in() {
        log.warn(format!(
            "text recognition: PaddleOCR failed on a page, the system's read it instead: {e}"
        ));
    }
    (out, run)
}

/// What [`prepare`] does with each page.
#[derive(Debug, Clone, Copy)]
struct Prep {
    /// The scanner delivers its pages upside down (iX1500): turned first, before anything else.
    upside_down: bool,
    /// The scan goes on past the paper: paper at its end means a part is missing.
    feeder_after_paper: bool,
    /// Look for dark streaks of a dirty glass (see [`crate::glass`]).
    streaks: bool,
    dpi: u16,
    /// Cut to the paper and straighten.
    crop: bool,
    /// With `crop`: also straighten by the lines of text (documents, not photos).
    straighten_text: bool,
    /// Colour, grey, black and white or decided per page (the scanner always sends colour).
    mode: lectoscan_doc::tone::Mode,
    /// Whiten the paper, remove shine-through and shading.
    clean: bool,
    /// Fill punch holes near the edges.
    holes: bool,
    /// Sharper, a little darker print.
    sharpen: bool,
    /// Gentle white balance and contrast for scanned photos.
    enhance_photo: bool,
    /// With `crop`: cut photos at their edges, without a margin.
    photo_cut: bool,
    find_pale: bool,
    /// JPEG quality of pages encoded again.
    quality: lectoscan_doc::mrc::Quality,
    /// Find the turn that makes the page readable.
    orient: bool,
    /// A file name pattern takes text from the document: the first page is read even when
    /// finding its turn does not read it.
    doc_text: bool,
    /// With `doc_text`: every page is read like the first, as each may start a document of
    /// its own (the profile splits).
    every_text: bool,
    /// Look for separator sheets (see [`crate::split`]).
    separators: bool,
    /// Tell from the text where documents begin (see [`split::find_documents`]).
    documents: bool,
    /// For telling dates far in the future apart.
    today: (i32, u8, u8),
    /// A scan with the automatic profile: tell what each page is (see `lectoscan_doc::kind`).
    automatic: bool,
    /// With `doc_text`: also read the first page as a business card, for the review (a profile
    /// writes contacts).
    cards: bool,
    /// The scan's profile is for documents: a page with very little text gets a hint (see
    /// `lectoscan_doc::quality`).
    text_profile: bool,
}

impl Prep {
    /// How pages that come at `dpi` are prepared with the settings `s` (their active profile),
    /// from a scanner that delivers them upright.
    fn of(s: &Settings, dpi: u16) -> Prep {
        let today = now_local();
        let automatic = s.active().is_some_and(|p| p.automatic);
        // splitting is the scan's profile's choice: separator sheets are left out right away
        let splits = s.active().map_or(Split::Off, Profile::splits);
        let pattern_text = uses_doc_parts(&s.name_pattern)
            || s.profiles.iter().any(|p| uses_doc_parts(&p.name_pattern));
        // the review shows what a receipt or business card says before saving
        let cards = s.profiles.iter().any(|p| p.card_vcard);
        let doc_text = pattern_text || cards || s.profiles.iter().any(|p| p.receipt_csv);
        Prep {
            upside_down: false,
            feeder_after_paper: false,
            streaks: false,
            dpi,
            // the automatic profile tells business cards and receipts by the paper's size
            crop: s.crop || automatic,
            // the crop switch of the main window counts; photos are never turned by text lines
            straighten_text: (s.crop || automatic) && s.active().is_none_or(Profile::is_document),
            mode: s.color_mode().doc_mode(),
            clean: s.active().is_none_or(Profile::cleans_background),
            holes: s.active().is_none_or(Profile::removes_holes),
            sharpen: s.active().is_some_and(|p| p.sharpen_text),
            enhance_photo: s.active().is_some_and(Profile::enhances_photos),
            photo_cut: s.active().is_some_and(Profile::is_photo),
            // the main window can switch to a profile that leaves blank pages out, and a sheet that
            // looks blank separates
            find_pale: automatic
                || splits == Split::Separator
                || s.drop_blank
                || s.profiles.iter().any(|p| p.drop_blank),
            quality: s
                .active()
                .map_or_else(Default::default, |p| p.file_size.quality()),
            orient: s.auto_rotate,
            // any profile may save these pages (the main window can switch); the automatic
            // profile looks for a till receipt's words on every page
            doc_text: doc_text || automatic || splits == Split::Content,
            // each page may start a document of its own
            every_text: (pattern_text && splits != Split::Off)
                || automatic
                || splits == Split::Content,
            separators: splits == Split::Separator,
            documents: splits == Split::Content,
            automatic,
            cards,
            text_profile: s.active().is_none_or(Profile::is_document),
            today: (today.year(), today.month().into(), today.day()),
        }
    }

    /// What the page preparation itself is asked to do.
    fn page_options(&self) -> lectoscan_doc::page::Options {
        lectoscan_doc::page::Options {
            dpi: self.dpi,
            crop: self.crop,
            straighten_text: self.straighten_text,
            mode: self.mode,
            clean: self.clean,
            holes: self.holes,
            sharpen: self.sharpen,
            enhance_photo: self.enhance_photo,
            photo_cut: self.photo_cut,
            find_pale: self.find_pale,
            quality: self.quality,
        }
    }
}

/// A page for [`prepare`]: as the scanner sent it, or as it was kept (see
/// [`crate::raw_scans`]) with the frame the user cut it with.
struct ToPrepare {
    page: Page,
    opt: Prep,
    frame: Option<lectoscan_doc::edit::Frame>,
}

/// How a page scanned at `dpi` is prepared for the profile `p` (as [`Core::scan_with`] does for
/// the active profile).
fn prep_of(p: &Profile, dpi: u16) -> lectoscan_doc::page::Options {
    lectoscan_doc::page::Options {
        dpi,
        crop: p.crop,
        straighten_text: p.crop && p.is_document(),
        mode: p.color.doc_mode(),
        clean: p.cleans_background(),
        holes: p.removes_holes(),
        sharpen: p.sharpen_text,
        enhance_photo: p.enhances_photos(),
        photo_cut: p.is_photo(),
        find_pale: p.drop_blank || p.automatic || p.splits() == Split::Separator,
        quality: p.file_size.quality(),
    }
}

/// Pages prepared side by side at most: each holds its decoded page and the text recognition's
/// copies, about 70 MB at 300 dpi (A4 on the feeder; measured with the `prepare_speed`
/// example)…
const PREP_THREADS: usize = 8;
/// …and at 600 dpi, where a page takes four times that.
const PREP_THREADS_600: usize = 2;

/// What a page takes at most with Tesseract, in MB: its own copies and, when its turn is not clear,
/// four programs that read it at the same time. Up to 300 dpi; a page at 600 dpi takes twice that.
const PAGE_MB: u64 = 500;

/// The memory this process can still take, in MB, where that is known (Linux: small computers and
/// containers run the service).
fn free_memory() -> Option<u64> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    let read = |p: &str| std::fs::read_to_string(p).ok();
    free_memory_in(
        &read("/proc/meminfo")?,
        read("/sys/fs/cgroup/memory.max").as_deref(),
        read("/sys/fs/cgroup/memory.current").as_deref(),
        read("/sys/fs/cgroup/memory.stat").as_deref(),
    )
}

/// See [`free_memory`]: from `/proc/meminfo` and, in a container with a limit, that, what it uses
/// and its `memory.stat` (files kept in memory give way).
fn free_memory_in(
    info: &str,
    limit: Option<&str>,
    used: Option<&str>,
    stat: Option<&str>,
) -> Option<u64> {
    let line = info.lines().find_map(|l| l.strip_prefix("MemAvailable:"))?;
    let kb: u64 = line.trim().strip_suffix("kB")?.trim().parse().ok()?;
    let number = |s: Option<&str>| s.and_then(|s| s.trim().parse::<u64>().ok());
    let files = stat.and_then(|s| s.lines().find_map(|l| l.strip_prefix("inactive_file ")));
    let used = number(used)
        .unwrap_or(0)
        .saturating_sub(number(files).unwrap_or(0));
    let left = number(limit).map(|l| l.saturating_sub(used) >> 20);
    Some((kb >> 10).min(left.unwrap_or(u64::MAX)))
}

/// How many pages are prepared side by side with `cores` processor cores at `dpi` and `free` MB of
/// memory. Each keeps about one core busy; two of them on four cores took half the time of one
/// after the other (measured with Tesseract).
fn prep_threads(cores: usize, dpi: u16, free: Option<u64>) -> usize {
    let most = if dpi >= 600 {
        PREP_THREADS_600
    } else {
        PREP_THREADS
    };
    let page = if dpi > 300 { 2 * PAGE_MB } else { PAGE_MB };
    let fit = free.map_or(most, |mb| usize::try_from(mb / page).unwrap_or(most));
    cores.min(fit).clamp(1, most)
}

/// A page after [`prepare`]: cut, maybe grey or black and white, and what was found out about
/// it.
#[derive(Debug)]
struct Prepared {
    page: Page,
    /// Nothing on it but paper.
    blank: bool,
    /// Colour, grey or black and white.
    tone: Tone,
    /// The black and white image (CCITT Group 4) of a black and white page.
    ccitt: Option<Vec<u8>>,
    /// The turn its text asks for; `None` when that cannot be told (or was not looked for).
    turn: Option<u16>,
    /// What the first page of a scan says about the document (see `lectoscan_doc::fields`).
    fields: Option<Fields>,
    /// How long reading the first page again for its text took, when that was needed.
    text_read: Option<Duration>,
    /// The texts of the QR codes on it, when looked for.
    codes: Vec<String>,
    /// It is a separator sheet of another program, when looked for.
    patch: bool,
    /// The page number printed on it, when looked for.
    page_no: Option<lectoscan_doc::page_no::PageNo>,
    /// What a document starting with it is (automatic profile; not for blank pages).
    kind: Option<DocKind>,
    /// The page as scanned, to prepare it again for another profile (automatic profile) or to
    /// cut it by hand (see [`Core::recrop`]).
    raw: Option<Vec<u8>>,
    /// The business card on it (first page, with [`Prep::cards`]).
    card: Option<lectoscan_doc::card::Card>,
    /// Words read on it, when it was read (for its turn or its text).
    words: Option<usize>,
    /// How light it is, and whether its text may stand askew (see `lectoscan_doc::quality`).
    brightness: lectoscan_doc::quality::Brightness,
    askew: bool,
    /// The scan ends before the paper does.
    cut_off: bool,
    /// Where dark streaks run along it as scanned (mm), when looked for.
    streaks: Option<Vec<f32>>,
}

/// Cuts a page to its paper, checks whether it is blank, cleans its background, converts it to
/// grey and finds the turn that makes it readable. A page that cannot be read stays as it is: no
/// turn, not blank. The `first` page of a scan (and the back of its first sheet, see
/// [`prepare_all`]) also gives what the document says about itself: from the reading for its
/// turn, read again (reduced in size) only when that gave no text and a pattern needs it.
fn prepare(job: ToPrepare, first: bool) -> Prepared {
    let ToPrepare {
        page: mut p,
        opt,
        frame,
    } = job;
    let first = first || opt.every_text;
    if opt.upside_down
        && let Ok(upright) = lectoscan_doc::page::turned_jpeg(&p.jpeg, 180)
    {
        p.jpeg = upright;
    }
    let streaks = opt
        .streaks
        .then(|| lectoscan_doc::page::decode(&p.jpeg).ok())
        .flatten()
        .map(|img| lectoscan_doc::streaks::dark_streaks(&img, opt.dpi));
    let raw = Some(p.jpeg.clone());
    let done = match &frame {
        Some(f) => lectoscan_doc::page::prepare_framed(&p.jpeg, f, opt.page_options()),
        None => lectoscan_doc::page::prepare(&p.jpeg, opt.page_options()),
    };
    let (blank, tone, ccitt, size, brightness, askew, cut_off) = match done {
        Ok(d) => {
            if let Some(jpeg) = d.jpeg {
                p.jpeg = jpeg;
                p.width = d.width;
                p.height = d.height;
            }
            (
                d.blank,
                d.tone,
                d.ccitt,
                (d.width, d.height),
                d.brightness,
                d.askew,
                // the scan's end is at the top of a page that was turned
                opt.feeder_after_paper
                    && if opt.upside_down {
                        d.paper_at_end.top
                    } else {
                        d.paper_at_end.bottom
                    },
            )
        }
        // stays as scanned: in colour
        Err(_) => (
            false,
            Tone::Color,
            None,
            (p.width, p.height),
            Default::default(),
            false,
            false,
        ),
    };
    // a blank page has nothing to read
    let reading = if opt.orient && !blank {
        lectoscan_doc::orient::upright_reading(&p.jpeg, opt.dpi, first && opt.doc_text)
            .unwrap_or_default()
    } else {
        lectoscan_doc::orient::Reading::default()
    };
    let mut text_read = None;
    let read_words = reading
        .lines
        .as_ref()
        .map(|l| l.iter().map(|line| line.words.len()).sum::<usize>());
    let lines = match reading.lines {
        // the turn comes from the system's text recognition; PaddleOCR reads the file name better
        Some(lines) if first && opt.doc_text && lectoscan_doc::paddle::in_use() => {
            let start = Instant::now();
            let better = lectoscan_doc::read_text(&p.jpeg, reading.turn.unwrap_or(0), opt.dpi)
                .ok()
                .flatten();
            text_read = Some(start.elapsed());
            better.filter(|l| !l.is_empty()).or(Some(lines))
        }
        Some(lines) if first => Some(lines),
        _ if first && opt.doc_text && !blank && !opt.orient => {
            let start = Instant::now();
            let lines = lectoscan_doc::ocr::read_text_scaled(
                &p.jpeg,
                0,
                opt.dpi,
                lectoscan_doc::orient::MAX_SIDE,
            )
            .ok()
            .flatten();
            text_read = Some(start.elapsed());
            lines
        }
        _ => None,
    };
    let words = lines
        .as_ref()
        .map(|l| l.iter().map(|line| line.words.len()).sum::<usize>());
    let card = match &lines {
        Some(l) if opt.cards => Some(lectoscan_doc::card::read(std::slice::from_ref(l))),
        _ => None,
    };
    let page_no = lines
        .as_deref()
        .filter(|_| opt.documents)
        .and_then(lectoscan_doc::page_no::page_number);
    let fields = lines.map(|l| lectoscan_doc::fields::suggest(&l, opt.today));
    let kind = (opt.automatic && !blank).then(|| {
        lectoscan_doc::kind::classify(&Look {
            picture: lectoscan_doc::kind::picture_share_jpeg(&p.jpeg, opt.dpi).unwrap_or(0.0),
            receipt_words: fields
                .as_ref()
                .is_some_and(|f| f.doc_type == Some(DocType::Receipt)),
            words,
            ..Look::sized(size.0, size.1, opt.dpi)
        })
    });
    // a code that cannot be read is no separator: the page stays a page
    let (codes, patch) = if opt.separators {
        lectoscan_doc::qr::read_separator(&p.jpeg, opt.dpi).unwrap_or_default()
    } else {
        Default::default()
    };
    Prepared {
        page: p,
        blank,
        tone,
        ccitt,
        turn: reading.turn,
        fields,
        text_read,
        codes,
        patch,
        page_no,
        kind,
        raw,
        card,
        words: words.or(read_words),
        brightness,
        askew,
        cut_off,
        streaks,
    }
}

/// Prepares the pages coming in through `rx` (numbered in scanner order) on `threads` threads
/// until the sender is dropped, each page as soon as a thread is free; returns them in scanner
/// order. Each thread reads with its own text recognition (Windows: its own `OcrEngine`;
/// elsewhere separate Tesseract runs). A page whose preparation crashes stays as scanned.
fn prepare_all(
    rx: std::sync::mpsc::Receiver<(usize, ToPrepare)>,
    doc_text: bool,
    threads: usize,
    tracker: &Tracker,
    log: &Log,
) -> Vec<Prepared> {
    let rx = Mutex::new(rx);
    let out: Mutex<Vec<(usize, Prepared)>> = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..threads.max(1) {
            scope.spawn(|| {
                loop {
                    // one thread waits for the next page, the others for their turn to wait
                    let next = rx.lock().unwrap_or_else(|p| p.into_inner()).recv();
                    let Ok((i, job)) = next else {
                        break;
                    };
                    let kept = job.page.clone();
                    // the first page, and the back of the first sheet: a sheet printed on one
                    // side only and fed the other way round has its text there (its front is
                    // blank and left out), and the document's text comes from the first page
                    // that has it
                    let first = i == 0 || (i == 1 && kept.side == Side::Back);
                    let done = std::panic::catch_unwind(move || prepare(job, first))
                        .unwrap_or_else(|_| {
                            log.error(format!("page preparation crashed on page {}", i + 1));
                            Prepared {
                                page: kept,
                                blank: false,
                                tone: Tone::Color,
                                ccitt: None,
                                turn: None,
                                fields: None,
                                text_read: None,
                                codes: Vec::new(),
                                patch: false,
                                page_no: None,
                                kind: None,
                                raw: None,
                                card: None,
                                words: None,
                                brightness: Default::default(),
                                askew: false,
                                cut_off: false,
                                streaks: None,
                            }
                        });
                    out.lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .push((i, done));
                    tracker.page_done();
                }
            });
        }
    });
    let mut out = out.into_inner().unwrap_or_else(|p| p.into_inner());
    out.sort_by_key(|(i, _)| *i);
    let out: Vec<Prepared> = out.into_iter().map(|(_, p)| p).collect();
    if doc_text && let Some(line) = name_page_log(&out) {
        log.info(line);
    }
    out
}

/// The log's line about the file name from the document (see [`doc_text_log`]): from the first
/// page of `pages` (in scanner order), or from the back of the first sheet when the first page
/// is blank and that back is not.
fn name_page_log(pages: &[Prepared]) -> Option<String> {
    let first = pages.first()?;
    match pages.get(1) {
        Some(back) if first.blank && !back.blank && back.page.side == Side::Back => {
            Some(doc_text_log(back, ", page 2 (page 1 is blank)"))
        }
        _ => Some(doc_text_log(first, "")),
    }
}

/// The name of a kind of document in the user's language, for file names.
pub fn doc_type_name(kind: DocType) -> String {
    match kind {
        DocType::Invoice => t("doctype.invoice"),
        DocType::Reminder => t("doctype.reminder"),
        DocType::CreditNote => t("doctype.credit_note"),
        DocType::Quote => t("doctype.quote"),
        DocType::OrderConfirmation => t("doctype.order_confirmation"),
        DocType::DeliveryNote => t("doctype.delivery_note"),
        DocType::Contract => t("doctype.contract"),
        DocType::Termination => t("doctype.termination"),
        DocType::Notice => t("doctype.notice"),
        DocType::BankStatement => t("doctype.bank_statement"),
        DocType::Receipt => t("doctype.receipt"),
        DocType::InsurancePolicy => t("doctype.insurance_policy"),
        DocType::Payslip => t("doctype.payslip"),
        DocType::MedicalLetter => t("doctype.medical_letter"),
    }
}

/// Why a scanner of another maker cannot be used, in the active language.
fn sane_error(e: &Error, label: &str) -> String {
    let Error::Unreachable(io) = e else {
        return net_error(e);
    };
    match io.kind() {
        std::io::ErrorKind::Unsupported => t("sane.missing"),
        std::io::ErrorKind::ResourceBusy => tf("sane.busy", &[("name", label)]),
        std::io::ErrorKind::PermissionDenied => tf("sane.no_access", &[("name", label)]),
        std::io::ErrorKind::BrokenPipe if io.get_ref().is_some() => {
            tf("sane.crashed", &[("name", label)])
        }
        _ => tf("sane.not_found", &[("name", label)]),
    }
}

type NetworkSearch = Box<dyn Fn() -> Vec<lectoscan_airscan::Found> + Send + Sync>;

/// The network scanners that answer now. Looks for some seconds.
async fn network_scanners() -> Vec<lectoscan_airscan::Found> {
    let looked = tokio::task::spawn_blocking(|| lectoscan_airscan::find(SEARCH));
    looked.await.ok().and_then(Result::ok).unwrap_or_default()
}

/// How long network scanners are looked for: a sleeping one takes a while to answer.
const SEARCH: Duration = Duration::from_secs(5);

/// The scanners of other makers for the choice in the settings: those in the network and, on
/// Linux, those SANE finds. Takes seconds.
pub async fn sane_scanners() -> Result<Vec<SaneScanner>, String> {
    let sane = async {
        if !lectoscan_sane::SUPPORTED {
            return Ok(Vec::new());
        }
        tokio::task::spawn_blocking(lectoscan_sane::devices)
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| sane_error(&e, "SANE"))
    };
    let (network, sane) = tokio::join!(network_scanners(), sane);
    let mut list: Vec<SaneScanner> = network
        .iter()
        .map(|f| SaneScanner::in_network(&f.address, &f.uuid, &f.name))
        .collect();
    let sane = match sane {
        // without SANE the network ones are there all the same
        Err(_) if !list.is_empty() => Vec::new(),
        r => r?,
    };
    // SANE's own AirScan drivers list the same scanners once more
    let twice = |name: &str| {
        !network.is_empty() && (name.starts_with("airscan:e") || name.starts_with("escl:"))
    };
    list.extend(
        sane.into_iter()
            .filter(|f| !twice(&f.name))
            .map(|f| SaneScanner {
                name: f.name,
                label: f.label,
            }),
    );
    Ok(list)
}

/// Whether `typed` is an address [`network_scanner_at`] asks at.
pub fn is_scanner_address(typed: &str) -> bool {
    lectoscan_airscan::is_address(typed)
}

/// The network scanner at the address somebody typed, for where the search does not reach.
pub async fn network_scanner_at(typed: &str) -> Result<SaneScanner, String> {
    if !is_scanner_address(typed) {
        return Err(t("sane.address_invalid"));
    }
    let f = lectoscan_airscan::at(typed)
        .await
        .map_err(|e| sane_error(&e, typed.trim()))?;
    let label = if f.name.is_empty() {
        &f.address
    } else {
        &f.name
    };
    Ok(SaneScanner::in_network(&f.address, &f.uuid, label))
}

/// What the log says about the double feed detection when a scan starts: `wanted` is the profile's
/// choice, which not every scanner follows.
fn double_feed_log(wanted: bool, model: Option<&Model>) -> &'static str {
    match (wanted, model) {
        (true, _) => "",
        (false, Some(m)) if !m.double_feed_switch => {
            ", double feed detection stays on (it cannot be switched off on this scanner yet)"
        }
        (false, _) => ", double feed detection off",
    }
}

/// What the first page gave for the file name, for the log: which parts were found (never their
/// text, which can name people), and how long reading it again took. `page` says which page
/// that is when it is not the first.
fn doc_text_log(p: &Prepared, page: &str) -> String {
    let found = p.fields.as_ref().map(|f| {
        [
            ("date", f.date.is_some()),
            ("sender", f.sender.is_some()),
            ("type", f.doc_type.is_some()),
            ("subject", f.subject.is_some()),
            ("amount", f.amount.is_some()),
            ("shop", f.shop.is_some()),
        ]
        .iter()
        .filter(|(_, has)| *has)
        .map(|(name, _)| *name)
        .collect::<Vec<_>>()
    });
    let what = match found {
        None => "no text".to_owned(),
        Some(f) if f.is_empty() => "nothing found".to_owned(),
        Some(f) => f.join(", "),
    };
    match p.text_read {
        Some(d) => format!(
            "file name from the document{page}: {what} (read in {:.1} s)",
            d.as_secs_f64()
        ),
        None => format!("file name from the document{page}: {what}"),
    }
}

/// The hints about each of a scan's `pages` (see `lectoscan_doc::quality`), with their final
/// `turns`. Blank pages get none here (the window marks those it keeps).
fn page_hints(pages: &[Prepared], turns: &[u16], prep: &Prep) -> Vec<Vec<PageMark>> {
    use lectoscan_doc::quality;
    // each sheet's paper in millimetres (width, length), in scan order
    let mm = |px: u32| px as f32 * 25.4 / f32::from(prep.dpi.max(1));
    let mut sheets: Vec<(u32, (f32, f32))> = Vec::new();
    for p in pages {
        let size = (mm(p.page.width), mm(p.page.height));
        match sheets.iter_mut().find(|(s, _)| *s == p.page.sheet) {
            Some((_, s)) if size.1 > s.1 => *s = size,
            Some(_) => {}
            None => sheets.push((p.page.sheet, size)),
        }
    }
    let long = quality::long_sheets(&sheets.iter().map(|(_, s)| *s).collect::<Vec<_>>());
    pages
        .iter()
        .zip(turns)
        .map(|(p, turn)| {
            let mut out = Vec::new();
            if p.blank {
                return out;
            }
            if p.brightness.dark() {
                out.push(PageMark::Dark);
            } else if p.brightness.light() {
                out.push(PageMark::Light);
            }
            if p.cut_off {
                out.push(PageMark::CutOff);
            }
            if p.askew {
                out.push(PageMark::Askew);
            }
            if *turn != 0 {
                out.push(PageMark::Turned(*turn));
            }
            // cards and photos have little text anyway
            let text_page = match p.kind {
                Some(kind) => kind == DocKind::Document,
                None => prep.text_profile,
            };
            if text_page && p.words.is_some_and(quality::little_text) {
                out.push(PageMark::LittleText);
            }
            if sheets
                .iter()
                .zip(&long)
                .any(|((s, _), l)| *l && *s == p.page.sheet)
            {
                out.push(PageMark::TwoSheets);
            }
            out
        })
        .collect()
}

/// The sheets whose scan ends before the paper does, for the message: `2` or `2, 5`.
fn cut_off_sheets(pages: &[Prepared]) -> String {
    let mut sheets: Vec<u32> = pages
        .iter()
        .filter(|p| p.cut_off)
        .map(|p| p.page.sheet)
        .collect();
    sheets.dedup();
    let sheets: Vec<String> = sheets.iter().map(u32::to_string).collect();
    sheets.join(", ")
}

/// The turn for each page: its own, and for a back side whose text tells nothing (and that is
/// not blank) the turn of the front of the same sheet. The iX1600 turns a sheet over along its
/// long edge, so both sides stand the same way up.
fn final_turns(pages: &[Prepared]) -> Vec<u16> {
    pages
        .iter()
        .map(|p| {
            let front = || {
                pages
                    .iter()
                    .find(|f| f.page.sheet == p.page.sheet && f.page.side == Side::Front)
                    .and_then(|f| f.turn)
            };
            match (p.turn, p.page.side) {
                (Some(turn), _) => turn,
                (None, Side::Back) if !p.blank => front().unwrap_or(0),
                (None, _) => 0,
            }
        })
        .collect()
}

/// Counts arrived and prepared pages and tells [`Core::scan_with`]'s caller.
struct Tracker {
    /// Pages arrived, pages prepared, the scanner is done.
    state: Mutex<(usize, usize, bool)>,
    report: Box<dyn Fn(ScanProgress) + Send + Sync>,
}

impl Tracker {
    fn new(report: impl Fn(ScanProgress) + Send + Sync + 'static) -> Tracker {
        Tracker {
            state: Mutex::new((0, 0, false)),
            report: Box::new(report),
        }
    }

    fn arrived(&self) {
        self.state.lock().unwrap_or_else(|p| p.into_inner()).0 += 1;
    }

    /// The scanner waits for another sheet, or got one.
    fn between(&self, waits: bool) {
        let _st = self.state.lock().unwrap_or_else(|p| p.into_inner());
        (self.report)(if waits {
            ScanProgress::Between
        } else {
            ScanProgress::Scanning
        });
    }

    /// Reports under the lock, so the counts never go backwards.
    fn page_done(&self) {
        let mut st = self.state.lock().unwrap_or_else(|p| p.into_inner());
        st.1 += 1;
        if st.2 {
            (self.report)(ScanProgress::Preparing {
                done: st.1,
                total: st.0,
            });
        }
    }

    fn scan_over(&self) {
        let mut st = self.state.lock().unwrap_or_else(|p| p.into_inner());
        st.2 = true;
        if st.0 > 0 {
            (self.report)(ScanProgress::Preparing {
                done: st.1,
                total: st.0,
            });
        }
    }
}

/// How far a scan is (see [`Core::scan_with`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "stage", rename_all = "snake_case")]
pub enum ScanProgress {
    /// The scanner feeds and sends pages.
    Scanning,
    /// All sheets so far are scanned, another one may be put in (see `Stop::between`). Goes back
    /// to `Scanning` with it.
    Between,
    /// The scanner is done; `done` of `total` pages are cut, checked and turned.
    Preparing {
        /// Pages ready.
        done: usize,
        /// Pages scanned.
        total: usize,
    },
}

/// A short message for the progress of a scan in the active language.
pub fn progress_message(p: ScanProgress) -> String {
    match p {
        ScanProgress::Scanning => t("scan.running"),
        ScanProgress::Between => t("scan.between"),
        ScanProgress::Preparing { done, total } => tf(
            "scan.preparing",
            &[("done", &done.to_string()), ("total", &total.to_string())],
        ),
    }
}

/// A short message for a connection state in the active language.
pub fn connection_message(c: &Connection) -> String {
    match c {
        Connection::Connected => t("status.connected"),
        Connection::ProfileMissing => t("status.profile_missing"),
        Connection::NotPaired => t("status.not_paired"),
        Connection::NotSelected => t("status.not_selected"),
        Connection::Busy => t("status.busy"),
        Connection::NotFound if lectoscan_net::lan::denied() => t("status.local_network"),
        Connection::NotFound => t("status.not_found"),
        Connection::Failed(m) => m.clone(),
    }
}

/// The log line of an automatic colour scan: what each page became, by sheet and side (as the
/// turned pages in [`scan_summary`]), never its content.
fn tone_summary(pages: &[Prepared]) -> String {
    let list: Vec<String> = pages
        .iter()
        .map(|p| {
            let side = match p.page.side {
                Side::Front => "front",
                Side::Back => "back",
            };
            format!("sheet {} {side} {}", p.page.sheet, p.tone.name())
        })
        .collect();
    format!("colour: {}", list.join(", "))
}

/// The log line of a scan with separator sheets: how many there were, how many named the next
/// document (never the names, which can name people) and how many documents there are.
fn document_summary(pages: &[split::ReadPage], marks: &[Mark]) -> String {
    let mut docs: Vec<&Mark> = marks.iter().collect();
    docs.dedup();
    format!(
        "split by the text: {} documents ({} pages with a page number, {} with a letterhead)",
        docs.len(),
        pages.iter().filter(|p| p.no.is_some()).count(),
        pages.iter().filter(|p| p.head.is_some()).count()
    )
}

fn separator_summary(pages: &[ScanPage], marks: &[Mark]) -> String {
    let mut sheets: Vec<u32> = Vec::new();
    let (mut named, mut foreign) = (0, 0);
    let mut docs: Vec<u32> = Vec::new();
    for (p, mark) in pages.iter().zip(marks) {
        match mark {
            Mark::Separator if sheets.last() != Some(&p.sheet) => {
                sheets.push(p.sheet);
                let patch = pages.iter().any(|q| q.sheet == p.sheet && q.patch);
                foreign += usize::from(patch);
                named += usize::from(
                    pages
                        .iter()
                        .filter(|q| q.sheet == p.sheet)
                        .flat_map(|q| &q.codes)
                        .any(|c| matches!(split::separator_code(c), Some(Some(_)))),
                );
            }
            Mark::Separator => {}
            Mark::Doc { nr, .. } => {
                if docs.last() != Some(nr) {
                    docs.push(*nr);
                }
            }
        }
    }
    format!(
        "separator sheets: {}, {named} of them naming the next document{}; {} documents",
        sheets.len(),
        if foreign > 0 {
            format!(", {foreign} with PATCHT or Patch T")
        } else {
            String::new()
        },
        docs.len()
    )
}

/// The log line after a scan: pages, blank ones, and every page turned upright (by sheet and side,
/// so it can be matched with the paper).
fn scan_summary(pages: &[PageInfo]) -> String {
    let mut line = format!(
        "scan finished: {} pages, {} of them blank",
        pages.len(),
        pages.iter().filter(|p| p.blank).count()
    );
    let turned: Vec<String> = pages
        .iter()
        .filter(|p| p.rotate != 0)
        .map(|p| format!("sheet {} {} {}°", p.sheet, p.side, p.rotate))
        .collect();
    if !turned.is_empty() {
        line.push_str("; turned: ");
        line.push_str(&turned.join(", "));
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_log_says_when_double_feed_detection_stays_on() {
        use lectoscan_proto::model::{IX1500, IX1600};
        assert_eq!(double_feed_log(true, Some(&IX1500)), "");
        assert!(double_feed_log(false, Some(&IX1600)).ends_with("detection off"));
        assert!(double_feed_log(false, None).ends_with("detection off"));
        assert!(double_feed_log(false, Some(&IX1500)).contains("stays on"));
    }

    fn page(sheet: u32, side: &'static str, rotate: u16, blank: bool) -> PageInfo {
        PageInfo {
            keep: None,
            id: 0,
            sheet,
            side,
            width: 10,
            height: 10,
            rotate,
            blank,
        }
    }

    /// A prepared side as [`prepare`] leaves it: blank or not, and the turn its text gave.
    fn side(sheet: u32, side: Side, blank: bool, turn: Option<u16>) -> Prepared {
        Prepared {
            page: Page {
                side,
                sheet,
                jpeg: Vec::new(),
                width: 10,
                height: 10,
            },
            blank,
            tone: Tone::Color,
            ccitt: None,
            turn,
            fields: None,
            text_read: None,
            codes: Vec::new(),
            patch: false,
            page_no: None,
            kind: None,
            raw: None,
            card: None,
            words: None,
            brightness: lectoscan_doc::quality::Brightness { mean: 240, ink: 20 },
            askew: false,
            cut_off: false,
            streaks: None,
        }
    }

    #[test]
    fn only_photo_profiles_cut_without_a_margin() {
        let mut p = Profile::default();
        assert!(p.is_document() && !prep_of(&p, 300).photo_cut);
        let mut s = Settings::default();
        assert!(!Prep::of(&s, 300).page_options().photo_cut);
        p.format = crate::profiles::Format::Jpeg;
        assert!(prep_of(&p, 300).photo_cut);
        s.profile = p.id.clone();
        s.profiles = vec![p];
        assert!(Prep::of(&s, 300).page_options().photo_cut);
    }

    #[test]
    fn pages_get_hints_about_their_look_text_and_length() {
        let prep = Prep {
            dpi: 100,
            crop: true,
            straighten_text: true,
            mode: lectoscan_doc::tone::Mode::Color,
            clean: true,
            holes: true,
            sharpen: false,
            enhance_photo: false,
            photo_cut: false,
            find_pale: false,
            quality: Default::default(),
            orient: true,
            doc_text: false,
            every_text: false,
            separators: false,
            documents: false,
            today: (2026, 12, 19),
            automatic: false,
            cards: false,
            text_profile: true,
            upside_down: false,
            feeder_after_paper: true,
            streaks: false,
        };
        // A4 at 100 dpi: 827 x 1169 px
        let a4 = |sheet: u32, side_: Side| Prepared {
            page: Page {
                width: 827,
                height: 1169,
                ..side(sheet, side_, false, None).page
            },
            words: Some(250),
            ..side(sheet, side_, false, None)
        };
        let pages = vec![
            a4(1, Side::Front),
            Prepared {
                blank: true,
                words: Some(0),
                ..a4(1, Side::Back)
            },
            Prepared {
                brightness: lectoscan_doc::quality::Brightness { mean: 40, ink: 5 },
                ..a4(2, Side::Front)
            },
            Prepared {
                brightness: lectoscan_doc::quality::Brightness {
                    mean: 248,
                    ink: 200,
                },
                askew: true,
                ..a4(3, Side::Front)
            },
            Prepared {
                words: Some(3),
                ..a4(4, Side::Front)
            },
            Prepared {
                page: Page {
                    height: 2100,
                    ..a4(5, Side::Front).page
                },
                ..a4(5, Side::Front)
            },
        ];
        let turns = [180, 0, 0, 90, 0, 0];
        let hints = page_hints(&pages, &turns, &prep);
        assert_eq!(hints[0], vec![PageMark::Turned(180)]);
        assert!(hints[1].is_empty(), "blank pages are the window's");
        assert_eq!(hints[2], vec![PageMark::Dark]);
        assert_eq!(
            hints[3],
            vec![PageMark::Light, PageMark::Askew, PageMark::Turned(90)]
        );
        assert_eq!(hints[4], vec![PageMark::LittleText]);
        assert_eq!(hints[5], vec![PageMark::TwoSheets]);
        // a profile for photos: little text says nothing
        let photos = Prep {
            text_profile: false,
            ..prep
        };
        assert!(page_hints(&pages, &turns, &photos)[4].is_empty());
    }

    #[test]
    fn every_kind_of_document_has_a_name_in_every_language() {
        for kind in DocType::ALL {
            let key = format!("doctype.{}", kind.key());
            for lang in Lang::ALL {
                let name = i18n::text(lang, &key);
                assert_ne!(name, key, "{lang:?}");
                assert!(!name.contains(['/', ':', '{']), "{name}");
            }
            assert!(!doc_type_name(kind).starts_with("doctype."));
        }
    }

    #[test]
    fn an_unclear_back_side_takes_the_turn_of_its_front() {
        let pages = [
            side(1, Side::Front, false, Some(180)),
            side(1, Side::Back, false, None),
            side(2, Side::Front, false, Some(90)),
            side(2, Side::Back, false, Some(270)),
            side(3, Side::Front, false, Some(180)),
            side(3, Side::Back, true, None),
            side(4, Side::Front, false, None),
            side(4, Side::Back, false, None),
            side(5, Side::Front, true, None),
            side(5, Side::Back, false, None),
        ];
        // sheet 1: the back follows; 2: the back's own reading wins; 3: a blank back stays as
        // it is; 4 and 5: the front tells nothing either
        assert_eq!(final_turns(&pages), [180, 180, 90, 270, 180, 0, 0, 0, 0, 0]);
    }

    #[test]
    fn a_back_follows_only_the_front_of_its_own_sheet() {
        // front only (simplex), or the front of sheet 1 missing: nothing to follow
        let pages = [
            side(1, Side::Back, false, None),
            side(2, Side::Front, false, Some(180)),
            side(3, Side::Front, false, None),
        ];
        assert_eq!(final_turns(&pages), [0, 180, 0]);
    }

    #[test]
    fn preparation_threads_stay_few_for_big_pages() {
        assert_eq!(prep_threads(1, 300, None), 1);
        assert_eq!(prep_threads(4, 300, None), 4);
        assert_eq!(prep_threads(64, 300, None), PREP_THREADS);
        assert_eq!(prep_threads(32, 600, None), PREP_THREADS_600);
        assert_eq!(prep_threads(0, 600, None), 1);
        // a small computer: as many as fit, one in any case
        assert_eq!(prep_threads(4, 300, Some(1200)), 2);
        assert_eq!(prep_threads(4, 300, Some(300)), 1);
        assert_eq!(prep_threads(4, 600, Some(1200)), 1);
        assert_eq!(prep_threads(4, 300, Some(8000)), 4);
    }

    #[test]
    fn the_free_memory_is_what_is_left_for_this_process() {
        let info = "MemTotal:  4000000 kB\nMemFree: 100 kB\nMemAvailable:    2048000 kB\n";
        assert_eq!(free_memory_in(info, None, None, None), Some(2000));
        // a container with a limit of its own: 1 GB, of which it uses 612 MB, 100 MB of them files
        let (limit, used) = (Some("1073741824\n"), Some("641728512\n"));
        let stat = Some("anon 1\ninactive_file 104857600\nactive_file 5\n");
        assert_eq!(free_memory_in(info, limit, used, stat), Some(512));
        assert_eq!(free_memory_in(info, Some("max\n"), used, stat), Some(2000));
        assert_eq!(free_memory_in("", None, None, None), None);
    }

    #[test]
    fn progress_reads_plainly() {
        assert_eq!(progress_message(ScanProgress::Scanning), "Scannt …");
        assert_eq!(
            progress_message(ScanProgress::Preparing {
                done: 12,
                total: 32
            }),
            "Seiten werden aufbereitet (12 von 32)"
        );
    }

    #[test]
    fn the_scan_summary_names_every_turned_page() {
        let pages = [
            page(1, "front", 0, false),
            page(1, "back", 0, true),
            page(2, "front", 180, false),
            page(2, "back", 0, false),
            page(3, "front", 0, false),
            page(3, "back", 90, false),
        ];
        assert_eq!(
            scan_summary(&pages),
            "scan finished: 6 pages, 1 of them blank; turned: sheet 2 front 180°, sheet 3 back 90°"
        );
    }

    #[test]
    fn the_scan_summary_stays_short_without_turned_pages() {
        let pages = [page(1, "front", 0, false), page(1, "back", 0, true)];
        assert_eq!(
            scan_summary(&pages),
            "scan finished: 2 pages, 1 of them blank"
        );
        assert_eq!(scan_summary(&[]), "scan finished: 0 pages, 0 of them blank");
    }

    #[test]
    fn the_colour_line_names_each_page_by_sheet_and_side() {
        let mut pages = [
            side(1, Side::Front, false, None),
            side(1, Side::Back, true, None),
            side(2, Side::Front, false, None),
        ];
        pages[1].tone = Tone::BlackWhite;
        pages[2].tone = Tone::Gray;
        assert_eq!(
            tone_summary(&pages),
            "colour: sheet 1 front colour, sheet 1 back BW, sheet 2 front grey"
        );
    }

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
        let m = save_error(f, &Error::from(ErrorKind::HostUnreachable));
        assert_eq!(m, r"Ordner Z:\Scans nicht erreichbar (Laufwerk getrennt?)");
        #[cfg(target_os = "linux")]
        assert_eq!(save_error(f, &Error::from_raw_os_error(112)), m);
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
    fn missing_text_recognition_is_told_once_until_it_reads_again() {
        let base = std::env::temp_dir().join(format!("lectoscan-ocrlog-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let core = Core::new(AppDirs { base: base.clone() });
        let warnings = || {
            core.log()
                .lines()
                .iter()
                .filter(|l| l.contains("text recognition is not available"))
                .count()
        };
        let missing = TextRun {
            read: 0,
            missing: 2,
        };
        let read = TextRun {
            read: 2,
            missing: 0,
        };
        // not wanted (text recognition off, or JPEG): nothing to say
        core.note_text_run(false, missing);
        assert_eq!(warnings(), 0);
        core.note_text_run(true, missing);
        core.note_text_run(true, missing);
        assert_eq!(warnings(), 1, "once, not for every scan");
        // installed meanwhile: it reads, and should it go missing again it is told again
        core.note_text_run(true, read);
        core.note_text_run(true, missing);
        assert_eq!(warnings(), 2);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn scanner_address_is_remembered_and_forgotten() {
        let base = std::env::temp_dir().join(format!("lectoscan-ip-{}", std::process::id()));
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
