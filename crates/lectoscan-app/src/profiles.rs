//! Scan profiles ("Vorlagen"): named sets of how to scan and where to save, chosen in the main
//! window before scanning; the panel's Scan button uses the one chosen last.
//!
//! Before profiles existed, Lectoscan had one set of settings plus four fixed quick choices
//! (document, grey, photo, front side only). [`defaults_from`] turns such settings into a first
//! list of profiles with the same choices, so nothing changes for someone updating.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use lectoscan_doc::kind::Kind;
use serde::{Deserialize, Serialize};

use crate::after_save::AfterSave;
use crate::settings::Settings;

/// Colour of the saved pages. The scanner always sends colour; grey and black and white are
/// made on the PC (see `lectoscan_doc::tone`). Black and white only reaches PDFs: JPEG files of
/// such pages are grey.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ColorMode {
    #[default]
    Color,
    Gray,
    /// Each page colour, grey or black and white, as it needs.
    Auto,
    /// Every page black and white (1 bit).
    BlackWhite,
}

impl ColorMode {
    /// Whether the scan values' colour switch is on for this mode: everything but grey.
    pub fn is_colour(self) -> bool {
        self != ColorMode::Gray
    }

    /// This mode after the scan values' colour switch was set to `colour`: off makes grey; on
    /// keeps the automatic and the black and white mode, and makes grey colour.
    pub fn with_colour(self, colour: bool) -> ColorMode {
        match (self, colour) {
            (_, false) => ColorMode::Gray,
            (ColorMode::Gray, true) => ColorMode::Color,
            (mode, true) => mode,
        }
    }

    /// What the page preparation does for this mode.
    pub fn doc_mode(self) -> lectoscan_doc::tone::Mode {
        use lectoscan_doc::tone::Mode;
        match self {
            ColorMode::Color => Mode::Color,
            ColorMode::Gray => Mode::Gray,
            ColorMode::Auto => Mode::Auto,
            ColorMode::BlackWhite => Mode::BlackWhite,
        }
    }

    /// A short English name for the log.
    pub fn log_name(self) -> &'static str {
        match self {
            ColorMode::Color => "colour",
            ColorMode::Gray => "grey",
            ColorMode::Auto => "automatic colour",
            ColorMode::BlackWhite => "black and white",
        }
    }
}

/// What a scan is saved as.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Format {
    /// One PDF with all pages.
    #[default]
    Pdf,
    /// One JPEG per page.
    Jpeg,
}

/// How a profile's PDFs are protected. PDF/A forbids encryption, so it is one or the other.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PdfProtection {
    /// PDF/A-2u for long-term archiving, opens without a password.
    #[default]
    Archive,
    /// Encrypted (AES-256); opening needs the password kept for the profile in the system's
    /// credential store (see [`crate::secrets`]), never in the settings file.
    Password,
}

/// Where a profile's PDFs go. JPEGs always go into the folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Destination {
    /// Into the profile's folder.
    #[default]
    Folder,
    /// To Paperless-ngx only (see [`crate::paperless`]); into the folder only when sending
    /// fails, so no scan is lost.
    Paperless,
    /// To Paperless-ngx and a copy into the folder.
    Both,
}

/// One place a profile saves to (see [`Profile::targets`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SaveTarget {
    /// A folder (on this PC or a network drive).
    Folder { path: PathBuf },
    /// Paperless-ngx with the profile's address, token and names (PDFs only; JPEGs go into the
    /// folder).
    Paperless,
    /// A WebDAV server with the profile's address, user, password and folder there (PDFs and
    /// JPEGs, see [`crate::webdav`]). An older Lectoscan skips it and keeps the rest.
    Webdav,
    /// S3 storage at the profile's [`Profile::s3`] (PDFs and JPEGs, see [`crate::s3`]). An older
    /// Lectoscan skips it and keeps the rest.
    S3,
}

impl SaveTarget {
    /// A folder target.
    pub fn folder(path: impl Into<PathBuf>) -> SaveTarget {
        SaveTarget::Folder { path: path.into() }
    }

    /// The folder, for a folder target.
    pub fn path(&self) -> Option<&Path> {
        match self {
            SaveTarget::Folder { path } => Some(path),
            SaveTarget::Paperless | SaveTarget::Webdav | SaveTarget::S3 => None,
        }
    }
}

/// Whether two folders are written alike (Windows: in any case, with either separator, with or
/// without a separator at the end).
pub fn same_folder(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| {
        let s = p.to_string_lossy().replace('\\', "/");
        let s = s.trim_end_matches('/').to_owned();
        if cfg!(windows) { s.to_lowercase() } else { s }
    };
    norm(a) == norm(b)
}

/// `list` without empty folders, without a folder written twice and with Paperless-ngx,
/// WebDAV and S3 at most once; the order stays.
pub fn clean_targets(list: Vec<SaveTarget>) -> Vec<SaveTarget> {
    let mut out: Vec<SaveTarget> = Vec::new();
    for t in list {
        let twice = match &t {
            SaveTarget::Folder { path } => {
                path.as_os_str().is_empty()
                    || out
                        .iter()
                        .any(|o| o.path().is_some_and(|q| same_folder(q, path)))
            }
            SaveTarget::Paperless | SaveTarget::Webdav | SaveTarget::S3 => out.contains(&t),
        };
        if !twice {
            out.push(t);
        }
    }
    out
}

/// How large the PDFs may get, from smallest to highest quality (ScanSnap Home's compression
/// levels 5 to 1). Normal is what Lectoscan always wrote (see `lectoscan_doc::mrc::Quality`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum FileSize {
    Smallest,
    Small,
    #[default]
    Normal,
    High,
    Highest,
}

impl FileSize {
    /// The quality the page preparation and the PDF writer use.
    pub fn quality(self) -> lectoscan_doc::mrc::Quality {
        use lectoscan_doc::mrc::Quality;
        match self {
            FileSize::Smallest => Quality::Smallest,
            FileSize::Small => Quality::Small,
            FileSize::Normal => Quality::Normal,
            FileSize::High => Quality::High,
            FileSize::Highest => Quality::Highest,
        }
    }
}

/// Whether a profile's scan becomes one PDF or several (see [`crate::split`]). JPEG files are
/// one per page anyway and never split.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Split {
    /// One PDF with all pages.
    #[default]
    Off,
    /// A new PDF after each separator sheet: a sheet blank on both sides, or one with the
    /// separator QR code (see [`crate::split::separator_code`]). The separator sheet is never
    /// saved.
    Separator,
    /// One PDF per sheet (front and back).
    Sheet,
    /// A new PDF every [`Profile::split_pages`] pages.
    Pages,
    /// A new PDF where the text says that a document begins (see
    /// [`crate::split::find_documents`]).
    Content,
}

/// What kind of document a profile is for, when the automatic profile chooses (see
/// [`choose`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UseFor {
    /// Letters, invoices, forms: everything that is none of the others.
    Documents,
    Receipts,
    Cards,
    Photos,
    /// Not chosen automatically.
    #[serde(rename = "none")]
    Nothing,
}

impl UseFor {
    /// What a profile is for by its panel icon (2 business card, 24 receipt, 12 photo, 7
    /// document), for profiles of a version without this choice.
    pub fn from_icon(icon: u16) -> UseFor {
        match icon {
            CARD_PANEL_ICON => UseFor::Cards,
            RECEIPT_PANEL_ICON => UseFor::Receipts,
            PHOTO_PANEL_ICON => UseFor::Photos,
            DEFAULT_PANEL_ICON => UseFor::Documents,
            _ => UseFor::Nothing,
        }
    }

    /// The use for a kind of document.
    pub fn of(kind: Kind) -> UseFor {
        match kind {
            Kind::Document => UseFor::Documents,
            Kind::Receipt => UseFor::Receipts,
            Kind::Card => UseFor::Cards,
            Kind::Photo => UseFor::Photos,
        }
    }
}

/// The page count a profile splits after (with [`Split::Pages`]) when none was chosen.
pub const DEFAULT_SPLIT_PAGES: u16 = 2;
/// The longest waiting time before a scan, in seconds, whatever the settings file says.
pub const MAX_SCAN_WAIT: u16 = 30;
/// The highest page count the profile editor accepts.
pub const MAX_SPLIT_PAGES: u16 = 999;

/// One profile. Missing fields take their defaults, so profiles written by an older version
/// still load.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Profile {
    /// Stable identifier (survives renaming); see [`new_id`].
    pub id: String,
    /// Name shown on the button.
    pub name: String,
    /// The main folder: the first folder of `targets` (a mirror of it for older versions, see
    /// [`Profile::fix_targets`]). Without a folder among the targets the PDFs go into it only
    /// when sending to Paperless-ngx fails, and JPEGs always.
    pub folder: PathBuf,
    /// File name pattern with `{datum}`, `{zeit}`, `{nr}` and the document's `{docdate}`,
    /// `{sender}`, `{type}`, `{subject}`, `{amount}`, `{shop}` (see
    /// [`crate::files::with_doc_parts`]).
    pub name_pattern: String,
    /// Resolution: 150, 200, 300 or 600.
    pub dpi: u16,
    pub color: ColorMode,
    /// Keep back sides.
    pub duplex: bool,
    pub format: Format,
    /// PDF/A or a password (PDF only).
    pub pdf_protection: PdfProtection,
    /// Searchable PDF (text layer). Not used for JPEG.
    pub ocr: bool,
    /// Leave blank pages out.
    pub drop_blank: bool,
    /// Turn pages that lie upside down or sideways.
    pub auto_rotate: bool,
    /// Cut each page to the paper and straighten it; documents (see [`Profile::is_document`])
    /// are also straightened by their lines of text.
    pub crop: bool,
    /// Whiten the paper and remove shine-through from the back (see `lectoscan_doc::clean`).
    /// `None` until chosen in the profile editor: then on for documents, off for JPEG and the
    /// photo icon (see [`Profile::cleans_background`]).
    pub clean_background: Option<bool>,
    /// Fill punch holes near the paper's edges with the paper around them (see
    /// `lectoscan_doc::holes`). `None` until chosen in the profile editor: then on for documents,
    /// off for JPEG and the photo icon (see [`Profile::removes_holes`]).
    pub remove_holes: Option<bool>,
    /// Sharper, a little darker print (see `lectoscan_doc::tone::sharpen_text`); off unless chosen.
    pub sharpen_text: bool,
    /// Gentle white balance and contrast for scanned photos (see `lectoscan_doc::photo::enhance`);
    /// off unless chosen, and only applied to photo profiles (see [`Profile::enhances_photos`]).
    pub enhance_photos: bool,
    /// The scanner stops when it pulls in two sheets at once (ultrasonic double feed detection,
    /// see `lectoscan_proto::mode::D4_DOUBLE_FEED`); the pages before stay. On unless switched
    /// off, as in ScanSnap Home.
    pub double_feed: bool,
    /// The profile's ID on the scanner's touch panel (32 hex digits), given once and kept when
    /// the profile is renamed or moved (see [`crate::panel::assign_ids`]); empty until then.
    pub panel_id: String,
    /// The icon the scanner's touch panel shows for the profile: the number ScanSnap Home calls
    /// `ProfileIcon` (see [`PANEL_ICONS`]), 1 to 30 (each shows a picture on the iX1600; higher
    /// numbers were not tried).
    pub panel_icon: u16,
    /// Where the PDFs go: the folder, Paperless-ngx or both. A mirror of `targets` for older
    /// versions (see [`Profile::fix_targets`]).
    pub destination: Destination,
    /// Where the files go, in order: any number of folders and Paperless-ngx at most once. Every
    /// target gets the same file name; the first folder is the main one (its file name pattern
    /// counts `{nr}`, receipts and business cards are read next to its file). Empty in
    /// profiles of a version without it: [`Profile::fix_targets`] makes it from `folder` and
    /// `destination`, which stay as its mirror so that an older version keeps the main folder.
    pub targets: Vec<SaveTarget>,
    /// Ask after the scan where to save (small and main window: the targets to tick). Saving
    /// right away (the Scan button setting) and the service use `targets` without asking.
    pub ask_targets: bool,
    /// The targets ticked when asked last (empty: none yet, the profile's own are ticked).
    pub last_targets: Vec<SaveTarget>,
    /// Paperless-ngx's address (`https://` unless the user typed `http://`); its API token is
    /// kept in the system's credential store (see [`crate::secrets`]), never here.
    pub paperless_url: String,
    /// Correspondent, document type and tags given to the uploaded documents, by name (looked
    /// up in Paperless-ngx; a name it does not know is left out). Empty: none.
    pub paperless_correspondent: String,
    pub paperless_document_type: String,
    pub paperless_tags: Vec<String>,
    /// The WebDAV server's address (`https://` unless the user typed `http://`), the user's name
    /// there and the folder below the address (`Scans/Post`, made when missing; empty: the
    /// address itself). The password is in the system's credential store.
    pub webdav_url: String,
    pub webdav_user: String,
    pub webdav_folder: String,
    /// The S3 storage with bucket, folder and access key; the secret key is in the system's
    /// credential store.
    pub s3: crate::s3::Place,
    /// Split a scan into several PDFs (PDF only, see [`Profile::splits`]).
    pub split: Split,
    /// Pages per PDF with [`Split::Pages`] (1 to [`MAX_SPLIT_PAGES`]).
    pub split_pages: u16,
    /// Read each saved document as a till receipt and add a line to the receipts list
    /// (`belege.csv` / `receipts.csv`) in the folder (see [`crate::extract`]).
    pub receipt_csv: bool,
    /// Read each saved document as a business card and write its contact as a vCard
    /// (`.vcf`) next to it.
    pub card_vcard: bool,
    /// The kind of document the automatic profile hands to this profile (see [`choose`]).
    /// `None` in profiles of a version without the choice: [`derive_uses`] sets it once from
    /// the panel icon.
    pub use_for: Option<UseFor>,
    /// The automatic profile: scans in colour at 300 dpi on both sides and saves each document
    /// with the profile for its kind (see [`choose`]). Its own folder, name pattern and
    /// processing are not used; its splitting tells where one document ends.
    pub automatic: bool,
    /// Write what the document says about itself into the PDF's metadata: title from its kind
    /// and sender, author, subject, keywords and its date. Off: only the file name as title,
    /// the times and the program.
    pub pdf_metadata: bool,
    /// How large the PDFs may get (JPEG quality, see [`FileSize`]).
    pub file_size: FileSize,
    /// High compression: colour and grey pages that are mostly print go into the PDF as a sharp
    /// text mask over a small background (see `lectoscan_doc::mrc`). PDF only.
    pub high_compression: bool,
    /// Continue scanning: when the feeder runs empty the document is not finished yet; the
    /// pages of the next scans with this profile are added to it until "Finish" or the timeout
    /// (see [`crate::feeder`]).
    pub continue_scanning: bool,
    /// Scan as soon as paper is put into the feeder while this profile is chosen on the panel
    /// (or active in the app), after a short wait (see [`crate::feeder::PaperWatch`]).
    pub scan_on_paper: bool,
    /// Seconds between starting a scan in the app or by shortcut and the scan, to put the paper
    /// in meanwhile (see [`Profile::wait_before_scan`]); 0: none. The Scan button on the scanner,
    /// `scan_on_paper`, "Scan more" while continuing, AirScan and scripts never wait.
    pub scan_wait_secs: u16,
    /// What happens with each document once it is saved (see [`crate::after_save`]).
    pub after_save: AfterSave,
    /// Optional recipients for new messages in the desktop mail program.
    pub email_to: String,
    /// The program [`AfterSave::OpenWith`] opens the documents with: a full path to an
    /// executable file; empty: none chosen yet.
    pub open_with: PathBuf,
}

/// The panel icon of a profile that has none chosen: the document icon.
pub const DEFAULT_PANEL_ICON: u16 = 7;
/// The highest panel icon number the profile editor accepts.
pub const MAX_PANEL_ICON: u16 = 30;
/// The panel icons with a name in the profile editor (ScanSnap Home's own profiles use them):
/// document, business card, photo, receipt, magazine.
pub const PANEL_ICONS: [u16; 5] = [7, 2, 12, 24, 15];
/// The panel icon of the photo profile among the defaults.
const PHOTO_PANEL_ICON: u16 = 12;
/// The panel icons of business cards and receipts.
const CARD_PANEL_ICON: u16 = 2;
const RECEIPT_PANEL_ICON: u16 = 24;
/// The resolution the automatic profile scans at: enough for text recognition on receipts and
/// business cards, and for photos to look fine on a screen.
pub const AUTOMATIC_DPI: u16 = 300;

/// `icon` if it is a panel icon number (1 to [`MAX_PANEL_ICON`]), else the default.
pub fn usable_panel_icon(icon: u16) -> u16 {
    if (1..=MAX_PANEL_ICON).contains(&icon) {
        icon
    } else {
        DEFAULT_PANEL_ICON
    }
}

impl Default for Profile {
    fn default() -> Self {
        let s = Settings::default();
        Profile {
            id: String::new(),
            name: String::new(),
            folder: s.folder,
            name_pattern: s.name_pattern,
            dpi: s.dpi,
            color: ColorMode::Color,
            duplex: s.duplex,
            format: Format::Pdf,
            pdf_protection: PdfProtection::Archive,
            ocr: s.ocr,
            drop_blank: s.drop_blank,
            auto_rotate: s.auto_rotate,
            crop: s.crop,
            clean_background: None,
            remove_holes: None,
            sharpen_text: false,
            enhance_photos: false,
            double_feed: true,
            panel_id: String::new(),
            panel_icon: DEFAULT_PANEL_ICON,
            destination: Destination::Folder,
            targets: Vec::new(),
            ask_targets: false,
            last_targets: Vec::new(),
            paperless_url: String::new(),
            paperless_correspondent: String::new(),
            paperless_document_type: String::new(),
            paperless_tags: Vec::new(),
            webdav_url: String::new(),
            webdav_user: String::new(),
            webdav_folder: String::new(),
            s3: crate::s3::Place::default(),
            split: Split::Off,
            split_pages: DEFAULT_SPLIT_PAGES,
            receipt_csv: false,
            card_vcard: false,
            use_for: None,
            automatic: false,
            pdf_metadata: true,
            file_size: FileSize::Normal,
            high_compression: false,
            continue_scanning: false,
            scan_on_paper: false,
            scan_wait_secs: 0,
            after_save: AfterSave::Nothing,
            email_to: String::new(),
            open_with: PathBuf::new(),
        }
    }
}

/// A new identifier, unique within this run and practically across runs (time plus counter).
pub fn new_id() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    format!("p{nanos:x}{:x}", COUNTER.fetch_add(1, Ordering::Relaxed))
}

impl Profile {
    /// A profile with the scan and save choices of `s` (the settings before profiles existed).
    pub fn from_settings(s: &Settings, name: &str) -> Profile {
        let mut p = Profile {
            id: new_id(),
            name: name.to_owned(),
            folder: s.folder.clone(),
            name_pattern: s.name_pattern.clone(),
            dpi: s.dpi,
            color: if s.color {
                ColorMode::Color
            } else {
                ColorMode::Gray
            },
            duplex: s.duplex,
            format: Format::Pdf,
            pdf_protection: PdfProtection::Archive,
            ocr: s.ocr,
            drop_blank: s.drop_blank,
            auto_rotate: s.auto_rotate,
            crop: s.crop,
            clean_background: None,
            panel_id: String::new(),
            panel_icon: DEFAULT_PANEL_ICON,
            ..Profile::default()
        };
        p.fix_targets();
        p
    }

    /// How its pages go into the PDF.
    pub fn compression(&self) -> lectoscan_doc::mrc::Compression {
        lectoscan_doc::mrc::Compression {
            quality: self.file_size.quality(),
            mrc: self.high_compression,
        }
    }

    /// Whether the profile scans documents: PDF files and not the photo icon. Photos (JPEG
    /// files or the photo icon) keep their paper tone and are not straightened by text lines.
    pub fn is_document(&self) -> bool {
        self.format == Format::Pdf && self.panel_icon != PHOTO_PANEL_ICON
    }

    /// Whether pages are cleaned (see `clean_background`): as chosen, else on for documents
    /// and off for photos (see [`Profile::is_document`]), which should keep their paper tone.
    pub fn cleans_background(&self) -> bool {
        self.clean_background.unwrap_or(self.is_document())
    }

    /// Whether punch holes are filled (see `remove_holes`): as chosen, else on for documents
    /// and off for photos (see [`Profile::is_document`]).
    pub fn removes_holes(&self) -> bool {
        self.remove_holes.unwrap_or(self.is_document())
    }

    /// Whether the profile scans photos: JPEG files, the photo icon, or chosen for photos under
    /// "Use for" (never the automatic profile itself, which delegates to the target profile).
    pub fn is_photo(&self) -> bool {
        !self.automatic && (!self.is_document() || self.uses() == UseFor::Photos)
    }

    /// Whether scanned photos get gentle white balance and contrast (see `enhance_photos`):
    /// only when chosen and only for photo profiles (see [`Profile::is_photo`]); documents are
    /// never changed.
    pub fn enhances_photos(&self) -> bool {
        self.enhance_photos && self.is_photo()
    }

    /// How the profile splits its scans: as chosen for PDFs, never for JPEG files (one per page
    /// anyway).
    pub fn splits(&self) -> Split {
        if self.format == Format::Pdf {
            self.split
        } else {
            Split::Off
        }
    }

    /// The pages per PDF with [`Split::Pages`], kept within 1 to [`MAX_SPLIT_PAGES`].
    pub fn pages_per_part(&self) -> u16 {
        self.split_pages.clamp(1, MAX_SPLIT_PAGES)
    }

    /// The seconds to wait before a scan started in the app, at most [`MAX_SCAN_WAIT`].
    pub fn wait_before_scan(&self) -> u16 {
        self.scan_wait_secs.min(MAX_SCAN_WAIT)
    }

    /// Whether the profile sends its files to Paperless-ngx (PDFs only).
    pub fn sends_to_paperless(&self) -> bool {
        self.format == Format::Pdf && self.destination != Destination::Folder
    }

    /// Whether the profile uploads its files to a WebDAV server.
    pub fn sends_to_webdav(&self) -> bool {
        self.targets.contains(&SaveTarget::Webdav)
    }

    /// Whether the profile uploads its files to S3 storage.
    pub fn sends_to_s3(&self) -> bool {
        self.targets.contains(&SaveTarget::S3)
    }

    /// The folders among the targets, the main one first.
    pub fn target_folders(&self) -> Vec<&Path> {
        self.targets.iter().filter_map(SaveTarget::path).collect()
    }

    /// Makes `targets` and its mirror (`folder`, `destination`) agree. Empty targets (a profile
    /// of an older version) are made from the mirror: the folder, Paperless-ngx or both. When the
    /// mirror says something else than the targets, it was changed by an older version or by a
    /// caller that knows only the mirror, and it wins: `folder` becomes the main folder (the
    /// other folders stay), `destination` adds or removes Paperless-ngx (and "Paperless only"
    /// the folders). The mirror knows nothing of WebDAV and S3: with them no folder is needed. Folders
    /// written twice and empty ones go. Changes nothing when they agree.
    pub fn fix_targets(&mut self) {
        let folder = || SaveTarget::folder(self.folder.clone());
        let mut list = if self.targets.is_empty() {
            match self.destination {
                Destination::Folder => vec![folder()],
                Destination::Paperless => vec![SaveTarget::Paperless],
                Destination::Both => vec![folder(), SaveTarget::Paperless],
            }
        } else {
            clean_targets(self.targets.clone())
        };
        let uploads = list.contains(&SaveTarget::Webdav) || list.contains(&SaveTarget::S3);
        if self.destination == Destination::Paperless {
            list.retain(|t| t.path().is_none());
        } else {
            match list.iter_mut().find(|t| t.path().is_some()) {
                Some(SaveTarget::Folder { path }) => {
                    if *path != self.folder {
                        path.clone_from(&self.folder);
                    }
                }
                _ if uploads && self.destination == Destination::Folder => {}
                _ => list.insert(0, folder()),
            }
        }
        if self.destination == Destination::Folder {
            list.retain(|t| *t != SaveTarget::Paperless);
        } else if !list.contains(&SaveTarget::Paperless) {
            list.push(SaveTarget::Paperless);
        }
        self.targets = clean_targets(list);
        self.last_targets = clean_targets(std::mem::take(&mut self.last_targets));
        self.mirror_targets();
    }

    /// Sets the targets (cleaned, see [`clean_targets`]); the mirror follows them. An empty list
    /// keeps the targets the mirror gives.
    pub fn set_targets(&mut self, list: Vec<SaveTarget>) {
        self.targets = clean_targets(list);
        if self.targets.is_empty() {
            self.fix_targets();
        } else {
            self.mirror_targets();
        }
    }

    /// `folder` and `destination` from the targets: the main folder (kept when there is none,
    /// as the place PDFs go when sending fails), and whether there are folders, Paperless-ngx
    /// or both.
    fn mirror_targets(&mut self) {
        if let Some(first) = self.targets.iter().find_map(SaveTarget::path) {
            self.folder = first.to_path_buf();
        }
        let folders = self.targets.iter().any(|t| t.path().is_some());
        let paperless = self.targets.contains(&SaveTarget::Paperless);
        self.destination = match (folders, paperless) {
            (_, false) => Destination::Folder,
            (false, true) => Destination::Paperless,
            (true, true) => Destination::Both,
        };
    }

    /// The automatic profile named `name` (see the field `automatic`), with a new id: separator
    /// sheets end a document.
    pub fn new_automatic(name: &str) -> Profile {
        let mut p = Profile {
            id: new_id(),
            name: name.to_owned(),
            automatic: true,
            split: Split::Separator,
            use_for: Some(UseFor::Nothing),
            ..Profile::default()
        };
        p.fix_automatic();
        p.fix_targets();
        p
    }

    /// Puts the values the automatic profile always scans with into it (nothing for another
    /// profile): colour, [`AUTOMATIC_DPI`], both sides, PDF, cut to the paper (the size tells
    /// business cards and receipts), turned upright. The documents' own profiles decide the
    /// rest when they are saved.
    pub fn fix_automatic(&mut self) {
        if !self.automatic {
            return;
        }
        self.dpi = AUTOMATIC_DPI;
        self.color = ColorMode::Color;
        self.duplex = true;
        self.format = Format::Pdf;
        self.crop = true;
        self.auto_rotate = true;
        self.use_for = Some(UseFor::Nothing);
        if self.split == Split::Off {
            self.split = Split::Separator;
        }
    }

    /// What the profile is for: as chosen, else by its panel icon (see [`UseFor::from_icon`]);
    /// the automatic profile is for nothing.
    pub fn uses(&self) -> UseFor {
        if self.automatic {
            return UseFor::Nothing;
        }
        self.use_for
            .unwrap_or_else(|| UseFor::from_icon(self.panel_icon))
    }
}

/// Sets what each profile is for where that was never chosen (profiles of an older version), by
/// its panel icon; the user's choices, names, folders and patterns stay. Returns whether
/// anything changed.
pub fn derive_uses(profiles: &mut [Profile]) -> bool {
    let mut changed = false;
    for p in profiles.iter_mut().filter(|p| p.use_for.is_none()) {
        p.use_for = Some(p.uses());
        changed = true;
    }
    changed
}

/// The profile the automatic profile saves a document of `kind` with: the first one for that
/// kind; else the first one for documents; else the first profile that is not automatic.
/// `None` only when every profile is automatic.
pub fn choose(profiles: &[Profile], kind: Kind) -> Option<&Profile> {
    let normal = || profiles.iter().filter(|p| !p.automatic);
    let first_for = |u: UseFor| normal().find(|p| p.uses() == u);
    first_for(UseFor::of(kind))
        .or_else(|| first_for(UseFor::Documents))
        .or_else(|| normal().next())
}

/// The file name of the document profile in new settings: date, sender, kind and subject read
/// from the letter. When nothing is found it falls back to the scan date, and saving never
/// overwrites a file of the same name.
pub const LETTER_PATTERN: &str = "{docdate} {sender} {type} {subject}";

/// The first profiles for settings that have none yet: the four former quick choices, all with
/// the folder, file name and processing of `s`. `names` are the shown names in this order:
/// document, grey, photo, front side only (the caller passes them in the user's language).
/// The one that matches `s` comes first, so the button scan keeps doing what it did.
pub fn defaults_from(s: &Settings, names: [&str; 4]) -> Vec<Profile> {
    let base = |name: &str, dpi: u16, color: ColorMode, duplex: bool| Profile {
        dpi,
        color,
        duplex,
        ..Profile::from_settings(s, name)
    };
    // the document profile names letters after what they say, unless the settings already
    // have a pattern of their own
    let letter = |p: Profile| {
        if p.name_pattern == Settings::default().name_pattern {
            Profile {
                name_pattern: LETTER_PATTERN.into(),
                ..p
            }
        } else {
            p
        }
    };
    let mut list = vec![
        letter(base(names[0], 300, ColorMode::Color, true)),
        base(names[1], 300, ColorMode::Gray, true),
        Profile {
            panel_icon: PHOTO_PANEL_ICON,
            ..base(names[2], 600, ColorMode::Color, true)
        },
        base(names[3], 300, ColorMode::Color, false),
    ];
    let current = Profile::from_settings(s, "");
    if let Some(i) = list.iter().position(|p| {
        p.dpi == current.dpi && p.color == current.color && p.duplex == current.duplex
    }) {
        let p = list.remove(i);
        list.insert(0, p);
    } else {
        // settings unlike all four (e.g. grey at 600 dpi): keep them as a profile of their own
        list.insert(0, letter(Profile::from_settings(s, names[0])));
    }
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    const NAMES: [&str; 4] = ["Dokument", "Grau", "Foto", "Einseitig"];

    #[test]
    fn ids_are_unique() {
        let a = new_id();
        let b = new_id();
        assert_ne!(a, b);
        assert!(a.starts_with('p'));
    }

    #[test]
    fn the_former_quick_choices_become_profiles_with_the_users_folder() {
        let s = Settings {
            folder: PathBuf::from("/scans"),
            name_pattern: "Post {nr}".into(),
            ocr: false,
            ..Settings::default()
        };
        let list = defaults_from(&s, NAMES);
        let names: Vec<&str> = list.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["Dokument", "Grau", "Foto", "Einseitig"]);
        assert_eq!(list[1].color, ColorMode::Gray);
        assert_eq!(list[2].dpi, 600);
        assert!(!list[3].duplex);
        let icons: Vec<u16> = list.iter().map(|p| p.panel_icon).collect();
        assert_eq!(icons, [7, 7, 12, 7], "document, grey, photo, one-sided");
        for p in &list {
            assert_eq!(p.folder, PathBuf::from("/scans"));
            assert_eq!(p.name_pattern, "Post {nr}");
            assert!(!p.ocr);
            assert_eq!(p.format, Format::Pdf);
        }
        // every profile has its own id
        let mut ids: Vec<&str> = list.iter().map(|p| p.id.as_str()).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), 4);
    }

    #[test]
    fn the_choice_in_use_comes_first() {
        // someone who scanned grey keeps scanning grey after the update
        let s = Settings {
            color: false,
            ..Settings::default()
        };
        let list = defaults_from(&s, NAMES);
        assert_eq!(list[0].name, "Grau");
        assert_eq!(list.len(), 4);
    }

    #[test]
    fn the_document_profile_names_letters_after_their_content() {
        let list = defaults_from(&Settings::default(), NAMES);
        assert_eq!(list[0].name, "Dokument");
        assert_eq!(list[0].name_pattern, LETTER_PATTERN);
        // the others keep the plain pattern
        assert!(
            list[1..]
                .iter()
                .all(|p| p.name_pattern == "{datum} Scan {nr}")
        );
        // a pattern of the user's own stays
        let own = Settings {
            name_pattern: "{datum} Post {nr}".into(),
            ..Settings::default()
        };
        assert!(
            defaults_from(&own, NAMES)
                .iter()
                .all(|p| p.name_pattern == "{datum} Post {nr}")
        );
    }

    #[test]
    fn settings_unlike_all_quick_choices_get_a_profile_of_their_own() {
        let s = Settings {
            color: false,
            dpi: 600,
            duplex: false,
            ..Settings::default()
        };
        let list = defaults_from(&s, NAMES);
        assert_eq!(list.len(), 5);
        assert_eq!(list[0].name, "Dokument");
        assert_eq!(
            (list[0].dpi, list[0].color, list[0].duplex),
            (600, ColorMode::Gray, false)
        );
    }

    #[test]
    fn profiles_of_an_older_version_still_load() {
        // a profile saved before `format` existed, plus a value this version does not know
        let p: Profile = serde_json::from_str(
            r#"{"id":"p1","name":"Brief","dpi":600,"color":"gray","duplex":false}"#,
        )
        .unwrap();
        assert_eq!(p.name, "Brief");
        assert_eq!(p.dpi, 600);
        assert_eq!(p.color, ColorMode::Gray);
        assert_eq!(p.format, Format::Pdf);
        assert_eq!(
            p.pdf_protection,
            PdfProtection::Archive,
            "no choice yet: PDF/A"
        );
        assert!(p.crop);
        assert_eq!(p.panel_icon, 7, "no icon yet: the document icon");
        assert_eq!(
            p.destination,
            Destination::Folder,
            "no choice yet: the folder"
        );
        assert!(p.paperless_url.is_empty() && p.paperless_tags.is_empty());
        assert!(!p.sends_to_paperless());
    }

    #[test]
    fn only_pdfs_go_to_paperless() {
        let mut p = Profile {
            destination: Destination::Both,
            ..Profile::default()
        };
        assert!(p.sends_to_paperless());
        p.format = Format::Jpeg;
        assert!(!p.sends_to_paperless(), "JPEGs stay in the folder");
    }

    #[test]
    fn photos_are_no_documents() {
        // documents are also straightened by their text lines, photos never
        let list = defaults_from(&Settings::default(), NAMES);
        let docs: Vec<bool> = list.iter().map(Profile::is_document).collect();
        assert_eq!(
            docs,
            [true, true, false, true],
            "document, grey, photo, one-sided"
        );
        let jpeg = Profile {
            format: Format::Jpeg,
            ..Profile::default()
        };
        assert!(!jpeg.is_document());
    }

    #[test]
    fn documents_are_cleaned_and_photos_not_unless_chosen() {
        let list = defaults_from(&Settings::default(), NAMES);
        let cleaned: Vec<bool> = list.iter().map(Profile::cleans_background).collect();
        assert_eq!(
            cleaned,
            [true, true, false, true],
            "document, grey, photo, one-sided"
        );
        let jpeg = Profile {
            format: Format::Jpeg,
            ..Profile::default()
        };
        assert!(!jpeg.cleans_background());
        // a choice made in the editor wins
        let photo_cleaned = Profile {
            clean_background: Some(true),
            ..list[2].clone()
        };
        assert!(photo_cleaned.cleans_background());
        let letter_raw = Profile {
            clean_background: Some(false),
            ..list[0].clone()
        };
        assert!(!letter_raw.cleans_background());
        // profiles of an older version have no choice yet; a broken value is no choice either
        let p: Profile = serde_json::from_str(r#"{"id":"p1","name":"Brief"}"#).unwrap();
        assert_eq!(p.clean_background, None);
        assert!(p.cleans_background());
        let p: Profile = serde_json::from_str(r#"{"id":"p1","clean_background":false}"#).unwrap();
        assert_eq!(p.clean_background, Some(false));
    }

    #[test]
    fn documents_lose_their_punch_holes_and_text_is_sharpened_only_when_chosen() {
        let list = defaults_from(&Settings::default(), NAMES);
        let holes: Vec<bool> = list.iter().map(Profile::removes_holes).collect();
        assert_eq!(
            holes,
            [true, true, false, true],
            "document, grey, photo, one-sided"
        );
        assert!(list.iter().all(|p| !p.sharpen_text));
        let jpeg = Profile {
            format: Format::Jpeg,
            ..Profile::default()
        };
        assert!(!jpeg.removes_holes());
        let kept = Profile {
            remove_holes: Some(false),
            ..list[0].clone()
        };
        assert!(!kept.removes_holes());
        // profiles of an older version have no choice yet
        let p: Profile = serde_json::from_str(r#"{"id":"p1","name":"Brief"}"#).unwrap();
        assert_eq!((p.remove_holes, p.sharpen_text), (None, false));
        assert!(p.removes_holes());
        let p: Profile =
            serde_json::from_str(r#"{"id":"p1","remove_holes":false,"sharpen_text":true}"#)
                .unwrap();
        assert_eq!((p.remove_holes, p.sharpen_text), (Some(false), true));
    }

    #[test]
    fn photos_are_enhanced_only_when_chosen_and_never_on_documents() {
        let list = defaults_from(&Settings::default(), NAMES);
        // off by default on every profile, including Foto
        assert!(
            list.iter()
                .all(|p| !p.enhance_photos && !p.enhances_photos())
        );
        // profiles of an older version have no choice yet: stays off
        let old: Profile = serde_json::from_str(r#"{"id":"p1","name":"Foto"}"#).unwrap();
        assert!(!old.enhance_photos);
        let chosen: Profile =
            serde_json::from_str(r#"{"id":"p1","panel_icon":12,"enhance_photos":true}"#).unwrap();
        assert!(chosen.enhance_photos && chosen.enhances_photos());
        // turning it on works for Foto, JPEG and PDF profiles chosen for photos
        let photo_pdf = Profile {
            enhance_photos: true,
            ..list[2].clone()
        };
        assert!(photo_pdf.enhances_photos());
        let photo_jpeg = Profile {
            format: Format::Jpeg,
            enhance_photos: true,
            ..Profile::default()
        };
        assert!(photo_jpeg.enhances_photos());
        let photo_use = Profile {
            use_for: Some(UseFor::Photos),
            enhance_photos: true,
            ..Profile::default()
        };
        assert!(photo_use.enhances_photos());
        // documents and the automatic profile are never enhanced even if the flag is set
        for doc in [&list[0], &list[1], &list[3]] {
            let p = Profile {
                enhance_photos: true,
                ..doc.clone()
            };
            assert!(!p.enhances_photos(), "{}", p.name);
        }
        let auto = Profile {
            enhance_photos: true,
            ..Profile::new_automatic("Automatisch")
        };
        assert!(!auto.enhances_photos());
    }

    #[test]
    fn double_feeds_are_detected_unless_switched_off() {
        let list = defaults_from(&Settings::default(), NAMES);
        assert!(list.iter().all(|p| p.double_feed));
        assert!(Profile::default().double_feed);
        // profiles of an older version know no such switch: detection stays on, as before
        let p: Profile = serde_json::from_str(r#"{"id":"p1","name":"Brief"}"#).unwrap();
        assert!(p.double_feed);
        let p: Profile = serde_json::from_str(r#"{"id":"p1","double_feed":false}"#).unwrap();
        assert!(!p.double_feed);
    }

    #[test]
    fn the_wait_before_a_scan_is_off_for_older_profiles_and_never_long() {
        let p: Profile = serde_json::from_str(r#"{"id":"p1","name":"Dokument"}"#).unwrap();
        assert_eq!(p.wait_before_scan(), 0);
        let p: Profile = serde_json::from_str(r#"{"id":"p1","scan_wait_secs":10}"#).unwrap();
        assert_eq!(p.wait_before_scan(), 10);
        let p: Profile = serde_json::from_str(r#"{"id":"p1","scan_wait_secs":3600}"#).unwrap();
        assert_eq!(p.wait_before_scan(), MAX_SCAN_WAIT);
    }

    #[test]
    fn only_pdfs_are_split_and_older_profiles_are_not() {
        let p: Profile = serde_json::from_str(r#"{"id":"p1","name":"Brief"}"#).unwrap();
        assert_eq!(p.split, Split::Off, "no choice yet: one PDF");
        assert_eq!(p.split_pages, DEFAULT_SPLIT_PAGES);
        let p: Profile = serde_json::from_str(r#"{"split":"separator","split_pages":3}"#).unwrap();
        assert_eq!(p.splits(), Split::Separator);
        assert_eq!(p.pages_per_part(), 3);
        let jpeg = Profile {
            format: Format::Jpeg,
            ..p
        };
        assert_eq!(
            jpeg.splits(),
            Split::Off,
            "JPEG files are one per page anyway"
        );
        for (n, per) in [(0, 1), (1, 1), (5, 5), (999, 999), (u16::MAX, 999)] {
            let p = Profile {
                split: Split::Pages,
                split_pages: n,
                ..Profile::default()
            };
            assert_eq!(p.pages_per_part(), per);
        }
    }

    #[test]
    fn panel_icons_outside_1_to_30_become_the_default() {
        assert_eq!(Profile::default().panel_icon, DEFAULT_PANEL_ICON);
        for icon in [1, 12, 30] {
            assert_eq!(usable_panel_icon(icon), icon);
        }
        for icon in [0, 31, 99, u16::MAX] {
            assert_eq!(usable_panel_icon(icon), DEFAULT_PANEL_ICON);
        }
        assert!(PANEL_ICONS.iter().all(|i| usable_panel_icon(*i) == *i));
    }
    #[test]
    fn older_profiles_get_their_use_from_the_panel_icon_once() {
        let mut list: Vec<Profile> = [7u16, 2, 24, 12, 15, 7]
            .iter()
            .map(|icon| Profile {
                panel_icon: *icon,
                ..Profile::default()
            })
            .collect();
        list[5].use_for = Some(UseFor::Photos);
        let before = list.clone();
        assert!(derive_uses(&mut list));
        let uses: Vec<UseFor> = list.iter().map(Profile::uses).collect();
        use UseFor::*;
        assert_eq!(
            uses,
            [Documents, Cards, Receipts, Photos, Nothing, Photos],
            "a choice made stays"
        );
        for (a, b) in list.iter().zip(&before) {
            assert_eq!(
                (&a.name, &a.folder, &a.name_pattern),
                (&b.name, &b.folder, &b.name_pattern)
            );
        }
        // once: changing the icon later does not change the use
        assert!(!derive_uses(&mut list));
        list[1].panel_icon = 7;
        assert_eq!(list[1].uses(), Cards);
        // as stored
        let p: Profile = serde_json::from_str(r#"{"id":"p1","use_for":"receipts"}"#).unwrap();
        assert_eq!(p.use_for, Some(Receipts));
        let p: Profile = serde_json::from_str(r#"{"id":"p1","use_for":"none"}"#).unwrap();
        assert_eq!(p.use_for, Some(Nothing));
        let p: Profile = serde_json::from_str(r#"{"id":"p1"}"#).unwrap();
        assert_eq!((p.use_for, p.automatic), (None, false));
        assert_eq!(
            serde_json::to_value(Nothing).unwrap(),
            serde_json::json!("none")
        );
    }

    #[test]
    fn older_profiles_get_their_targets_from_folder_and_destination() {
        let folder = SaveTarget::folder("/scans");
        for (dest, want) in [
            (Destination::Folder, vec![folder.clone()]),
            (Destination::Paperless, vec![SaveTarget::Paperless]),
            (
                Destination::Both,
                vec![folder.clone(), SaveTarget::Paperless],
            ),
        ] {
            let mut p: Profile = serde_json::from_value(serde_json::json!({
                "id": "p1", "folder": "/scans", "destination": dest,
            }))
            .unwrap();
            assert!(p.targets.is_empty(), "nothing stored yet");
            p.fix_targets();
            assert_eq!(p.targets, want, "{dest:?}");
            assert_eq!(
                (p.folder.as_path(), p.destination),
                (Path::new("/scans"), dest),
                "the mirror stays"
            );
            let again = p.clone();
            p.fix_targets();
            assert_eq!(p, again, "once agreed, nothing changes");
        }
    }

    #[test]
    fn the_mirror_follows_the_targets_and_wins_when_changed_alone() {
        let mut p = Profile::default();
        p.set_targets(vec![
            SaveTarget::folder("/nas/post"),
            SaveTarget::Paperless,
            SaveTarget::folder("/home/scans"),
            SaveTarget::folder("/nas/post/"),
            SaveTarget::Paperless,
            SaveTarget::folder(""),
        ]);
        assert_eq!(
            p.targets,
            vec![
                SaveTarget::folder("/nas/post"),
                SaveTarget::Paperless,
                SaveTarget::folder("/home/scans")
            ],
            "twice and empty ones go"
        );
        assert_eq!(p.folder, PathBuf::from("/nas/post"), "the main folder");
        assert_eq!(p.destination, Destination::Both);
        assert_eq!(
            p.target_folders(),
            [Path::new("/nas/post"), Path::new("/home/scans")]
        );
        // an older version changed the folder: the main folder follows, the others stay
        let mut older = p.clone();
        older.folder = PathBuf::from("/elsewhere");
        older.fix_targets();
        assert_eq!(
            older.target_folders(),
            [Path::new("/elsewhere"), Path::new("/home/scans")]
        );
        assert!(older.targets.contains(&SaveTarget::Paperless));
        // …switched to the folder only: no Paperless-ngx
        let mut older = p.clone();
        older.destination = Destination::Folder;
        older.fix_targets();
        assert!(!older.targets.contains(&SaveTarget::Paperless));
        assert_eq!(older.target_folders().len(), 2);
        // …to Paperless-ngx only: no folders, the main folder stays the place for failures
        let mut older = p.clone();
        older.destination = Destination::Paperless;
        older.fix_targets();
        assert_eq!(older.targets, vec![SaveTarget::Paperless]);
        assert_eq!(older.folder, PathBuf::from("/nas/post"));
        // Paperless-ngx only, then a folder again
        let mut q = older.clone();
        q.destination = Destination::Both;
        q.fix_targets();
        assert_eq!(
            q.targets,
            vec![SaveTarget::folder("/nas/post"), SaveTarget::Paperless]
        );
        // an empty list takes what the mirror says
        let mut q = p.clone();
        q.set_targets(Vec::new());
        assert_eq!(
            q.targets,
            vec![SaveTarget::folder("/nas/post"), SaveTarget::Paperless]
        );
        // stored as an older version can read it
        let v = serde_json::to_value(&p).unwrap();
        assert_eq!(v["folder"], "/nas/post");
        assert_eq!(v["destination"], "both");
        assert_eq!(
            v["targets"][0],
            serde_json::json!({"kind": "folder", "path": "/nas/post"})
        );
        assert_eq!(v["targets"][1], serde_json::json!({"kind": "paperless"}));
        assert_eq!(v["ask_targets"], false);
    }

    fn named(name: &str, use_for: UseFor) -> Profile {
        Profile {
            id: name.to_lowercase(),
            name: name.into(),
            use_for: Some(use_for),
            ..Profile::default()
        }
    }

    #[test]
    fn each_kind_goes_to_the_first_profile_for_it_else_to_documents() {
        let list = vec![
            Profile::new_automatic("Automatisch"),
            named("Grau", UseFor::Nothing),
            named("Briefe", UseFor::Documents),
            named("Quittungen", UseFor::Receipts),
            named("Belege", UseFor::Receipts),
            named("Karten", UseFor::Cards),
        ];
        let name = |k: Kind| choose(&list, k).unwrap().name.as_str();
        assert_eq!(name(Kind::Document), "Briefe");
        assert_eq!(name(Kind::Receipt), "Quittungen", "marked twice: the first");
        assert_eq!(name(Kind::Card), "Karten");
        assert_eq!(name(Kind::Photo), "Briefe", "none for photos: documents");
        // nothing marked for documents: the first profile that is not automatic
        let list = vec![
            Profile::new_automatic("Automatisch"),
            named("Grau", UseFor::Nothing),
            named("Fotos", UseFor::Photos),
        ];
        assert_eq!(choose(&list, Kind::Document).unwrap().name, "Grau");
        assert_eq!(choose(&list, Kind::Photo).unwrap().name, "Fotos");
        assert!(choose(&list[..1], Kind::Document).is_none());
    }

    #[test]
    fn the_automatic_profile_always_scans_colour_300_dpi_both_sides() {
        let mut p = Profile::new_automatic("Automatisch");
        assert!(p.automatic && !p.id.is_empty());
        assert_eq!(p.split, Split::Separator);
        p.dpi = 600;
        p.color = ColorMode::Gray;
        p.duplex = false;
        p.format = Format::Jpeg;
        p.crop = false;
        p.split = Split::Off;
        p.use_for = Some(UseFor::Receipts);
        p.fix_automatic();
        assert_eq!(
            (p.dpi, p.color, p.duplex, p.format, p.crop),
            (300, ColorMode::Color, true, Format::Pdf, true)
        );
        assert_eq!(
            p.split,
            Split::Separator,
            "it needs a way to tell documents apart"
        );
        assert_eq!(p.uses(), UseFor::Nothing);
        // its own splitting choice stays
        p.split = Split::Sheet;
        p.fix_automatic();
        assert_eq!(p.split, Split::Sheet);
        // other profiles stay as they are
        let mut q = Profile {
            dpi: 600,
            ..Profile::default()
        };
        q.fix_automatic();
        assert_eq!(q.dpi, 600);
    }
}
