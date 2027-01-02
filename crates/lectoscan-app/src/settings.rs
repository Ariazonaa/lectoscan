//! App settings, stored as JSON in the app folder.

use std::path::{Path, PathBuf};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

use crate::i18n::{self, Lang};
use crate::profiles::{ColorMode, Format, Profile, defaults_from, derive_uses};
use crate::scanner_folders::ScannerFolder;

/// What happens when the Scan button on the panel is pressed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AfterButton {
    /// Small window: check the name, save.
    SmallWindow,
    /// Save at once in the default folder.
    SaveDirectly,
    /// Open the main window to check the pages.
    MainWindow,
}

/// What reads the text on the pages (desktop app; the service has its own option).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OcrEngine {
    /// The system's text recognition: Windows' own, macOS' Vision, Tesseract.
    #[default]
    System,
    /// The PaddleOCR models, once loaded (see [`crate::text_models`]).
    Paddle,
}

/// The language of the window and messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    /// As the system, English when the app does not speak its language.
    #[default]
    Auto,
    /// German.
    De,
    /// English.
    En,
    /// French.
    Fr,
    /// Spanish.
    Es,
    /// Italian.
    It,
}

impl Language {
    /// The language to use now (`Auto` asks the system).
    pub fn resolve(self) -> Lang {
        match self {
            Language::Auto => i18n::detect(),
            Language::De => Lang::De,
            Language::En => Lang::En,
            Language::Fr => Lang::Fr,
            Language::Es => Lang::Es,
            Language::It => Lang::It,
        }
    }
}

/// How the windows look.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Appearance {
    /// White on true black.
    #[default]
    Black,
    /// Josh Kerr's look: translucent panels over soft crimson light.
    Glass,
    /// Dark on near white.
    Light,
    /// Soft light text on dark grey.
    Grey,
    /// Dark on a paper-like ground, with little glare.
    Warm,
    /// White on black with bright lines.
    Contrast,
    /// Light or black as the system, also when it changes.
    System,
}

impl Appearance {
    /// Every choice in the order offered.
    pub const ALL: [Appearance; 7] = [
        Appearance::Black,
        Appearance::Glass,
        Appearance::Light,
        Appearance::Grey,
        Appearance::Warm,
        Appearance::Contrast,
        Appearance::System,
    ];

    /// The id as stored in the settings, also the theme's in the windows' pages.
    pub fn id(self) -> &'static str {
        match self {
            Appearance::Black => "black",
            Appearance::Glass => "glass",
            Appearance::Light => "light",
            Appearance::Grey => "grey",
            Appearance::Warm => "warm",
            Appearance::Contrast => "contrast",
            Appearance::System => "system",
        }
    }

    /// Its name in the user's language.
    pub fn title(self) -> String {
        match self {
            Appearance::Black => i18n::t("settings.appearance.black"),
            Appearance::Glass => i18n::t("settings.appearance.glass"),
            Appearance::Light => i18n::t("settings.appearance.light"),
            Appearance::Grey => i18n::t("settings.appearance.grey"),
            Appearance::Warm => i18n::t("settings.appearance.warm"),
            Appearance::Contrast => i18n::t("settings.appearance.contrast"),
            Appearance::System => i18n::t("settings.appearance.system"),
        }
    }
}

/// An accent colour offered in the settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AccentView {
    pub colour: &'static str,
    /// In the active language.
    pub name: String,
}

/// The accent colours to choose from, in the order offered. No red: it says that something is
/// wrong (it can still be picked as one's own).
pub fn accents() -> Vec<AccentView> {
    let view = |colour, name| AccentView { colour, name };
    vec![
        view("#2f6bff", i18n::t("settings.accent.blue")),
        view("#14b8a6", i18n::t("settings.accent.teal")),
        view("#22c55e", i18n::t("settings.accent.green")),
        view("#eab308", i18n::t("settings.accent.yellow")),
        view("#f97316", i18n::t("settings.accent.orange")),
        view("#ec4899", i18n::t("settings.accent.pink")),
        view("#8b5cf6", i18n::t("settings.accent.violet")),
    ]
}

/// `#rrggbb` in lower case, or empty for anything else (it goes into the pages as it is).
fn read_accent<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let v = serde_json::Value::deserialize(d)?;
    let ok = |s: &&str| {
        s.strip_prefix('#')
            .is_some_and(|h| h.len() == 6 && h.bytes().all(|b| b.is_ascii_hexdigit()))
    };
    Ok(v.as_str().filter(ok).unwrap_or("").to_ascii_lowercase())
}

/// Everything the user can set.
///
/// The scan and save values (`folder` to `drop_blank`) always mirror the active profile: what
/// scans and saves reads them, and an older Lectoscan (which knows no profiles) still finds the
/// values in use. [`Settings::select`] copies a profile into them, [`Settings::sync_active`]
/// copies them back into the active profile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Default folder for PDFs.
    pub folder: PathBuf,
    /// File name pattern with `{datum}` (or `{date}`), `{zeit}` (or `{time}`), `{nr}` and the
    /// document's `{docdate}`, `{sender}`, `{type}`, `{subject}`.
    pub name_pattern: String,
    /// Behaviour of the panel's Scan button.
    pub after_button: AfterButton,
    /// Start with Windows (in the notification area).
    pub autostart: bool,
    /// Resolution: 150, 200, 300 or 600.
    pub dpi: u16,
    /// Colour (`true`) or grey. The scanner always sends colour; grey pages are converted on the
    /// PC and get smaller.
    pub color: bool,
    /// Keep back sides.
    pub duplex: bool,
    /// Cut each page to the paper and straighten it (business cards, skewed sheets).
    pub crop: bool,
    /// Turn pages that lie upside down or sideways, found by reading their text.
    pub auto_rotate: bool,
    /// Recognise the text when saving and put it into the PDF as an invisible layer (searchable,
    /// text can be copied).
    pub ocr: bool,
    /// Folders saved into lately, newest first (offered next to the name).
    pub recent_folders: Vec<PathBuf>,
    /// Further folders offered when a profile asks where to save after the scan (see
    /// [`Profile::ask_targets`]), besides the profile's own targets.
    pub favorite_folders: Vec<PathBuf>,
    /// Leave blank pages (empty back sides) out of the PDF.
    pub drop_blank: bool,
    /// Look for a new version at start and once a day (installing always waits for a click).
    pub update_check: bool,
    /// Language of the window and messages.
    pub language: Language,
    /// How the windows look (desktop app; the service has none).
    pub appearance: Appearance,
    /// Accent colour of the windows as `#rrggbb`, empty for the theme's own. Anything else reads
    /// as empty.
    #[serde(deserialize_with = "read_accent")]
    pub accent: String,
    /// Scan profiles in the order shown (see [`crate::profiles`]); empty only in files written
    /// before profiles existed, filled by [`Settings::ensure_profiles`].
    pub profiles: Vec<Profile>,
    /// Id of the active profile: chosen last in the main window or on the scanner's panel, used
    /// by the panel's Scan button.
    pub profile: String,
    /// Show the profiles on the scanner's touch panel: all of them are written there, and the
    /// panel's Scan button scans with the one chosen on the panel. Off: only the single profile
    /// "Lectoscan", and the Scan button uses the active profile.
    pub panel_profiles: bool,
    /// Shared folders the scanner saves to by itself, on the panel after the profiles (iX1600).
    pub scanner_folders: Vec<ScannerFolder>,
    /// The languages the text recognition reads in, the main one first: Windows language tags
    /// (`de-DE`) or Tesseract codes (`deu`). Empty: automatic (see
    /// [`lectoscan_doc::ocr::set_languages`]).
    pub ocr_languages: Vec<String>,
    /// What reads the text on the pages.
    pub ocr_engine: OcrEngine,
    /// Scripts and Home Assistant: the local API and MQTT (desktop app; the service takes its
    /// own switches).
    pub automation: Automation,
    /// Notifications on the phone (see [`crate::push`]).
    pub push: crate::push::Push,
    /// Offer the scanner to other devices on the local network (desktop app; the service takes
    /// its own switches).
    pub airscan: AirScan,
    /// A scanner of another maker, used through SANE instead of a ScanSnap (Linux); `None`: a
    /// ScanSnap.
    #[serde(deserialize_with = "read_sane")]
    pub sane: Option<SaneScanner>,
    /// The paper such a scanner reads.
    pub sane_paper: SanePaper,
    /// Which ScanSnap is used when there are several (see [`UseScanner`]); empty: the first one,
    /// on USB before Wi-Fi.
    pub use_scanner: String,
    /// Continue scanning (see [`Profile::continue_scanning`]): seconds without a new scan after
    /// which the collected document is finished by itself; 0: never.
    pub continue_timeout_secs: u32,
    /// Scanning as soon as paper is in the feeder (see [`Profile::scan_on_paper`]): seconds the
    /// paper must rest there first, so the stack can be squared.
    pub paper_settle_secs: u32,
    /// Show a notification after saving (Windows toast, Linux desktop notification) while no
    /// Lectoscan window is in view: "Saved: <name> in <folder>", a click opens it. Never with
    /// the document's text.
    pub notify_saved: bool,
    /// A keyboard shortcut starts a scan with the active profile from anywhere, also with the
    /// window hidden (desktop app); the pages go where the Scan button setting says. Off until
    /// switched on.
    pub scan_hotkey: bool,
    /// That shortcut, written as [`crate::hotkey::normalize`] writes it (`Ctrl+Alt+S`); kept
    /// while the shortcut is off.
    pub scan_hotkey_keys: String,
    /// Keep the pages of saved documents as scanned, to work on a document again (desktop app;
    /// see [`crate::raw_scans`]). Off until switched on: they are private and take space.
    pub raw_keep: bool,
    /// How many days they are kept…
    pub raw_days: u32,
    /// …and how many MB they take together at most.
    pub raw_limit_mb: u32,
    /// Say when the scanner's glass seems dirty: a dark line at the same place on several
    /// sheets (see [`crate::glass`]). Off until switched on.
    pub glass_check: bool,
}

/// The port the local API listens on unless another is set.
pub const DEFAULT_API_PORT: u16 = 8765;

/// Scripts and Home Assistant (crate `lectoscan-automation`). Both are off until switched on; the
/// API token and the MQTT password are kept in the credential store, never here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Automation {
    /// The local HTTP API on 127.0.0.1 (this computer only), with a token.
    pub api: bool,
    /// Its port.
    pub api_port: u16,
    /// Publish to an MQTT broker, with Home Assistant discovery.
    pub mqtt: bool,
    /// The broker: `mqtt://host:1883`, or `mqtts://host:8883` with TLS.
    pub mqtt_url: String,
    /// The user name at the broker; empty: none.
    pub mqtt_user: String,
}

impl Default for Automation {
    fn default() -> Self {
        Automation {
            api: false,
            api_port: DEFAULT_API_PORT,
            mqtt: false,
            mqtt_url: String::new(),
            mqtt_user: String::new(),
        }
    }
}

/// A scanner of another maker: one SANE lists, or one in the network ([`network`](Self::network)).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SaneScanner {
    /// SANE's name for it.
    pub name: String,
    /// Maker and model, for people.
    pub label: String,
}

/// The largest sheet a scanner used through SANE reads: it does not say where the paper ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SanePaper {
    #[default]
    A4,
    Letter,
    Legal,
    /// All the scanner can read. A value of a newer version reads as this: nothing is cut off.
    #[serde(other)]
    Full,
}

/// A choice this version cannot read counts as none.
/// [`Settings::use_scanner`], understood.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UseScanner {
    /// The first one found, on USB before Wi-Fi.
    First,
    /// The one on Wi-Fi, whatever is plugged in; with its serial number (or model) only that one.
    Wifi(Option<String>),
    /// The one with this name on USB, never another one.
    Usb(String),
}

impl UseScanner {
    /// `""`, `"wifi"`, `"wifi:<serial number>"` or `"usb:<name>"`; anything else counts as empty.
    pub fn of(text: &str) -> UseScanner {
        match text.split_once(':') {
            Some(("usb", name)) if !name.is_empty() => UseScanner::Usb(name.to_owned()),
            Some(("wifi", who)) if !who.is_empty() => UseScanner::Wifi(Some(who.to_owned())),
            None if text == "wifi" => UseScanner::Wifi(None),
            _ => UseScanner::First,
        }
    }
}

/// How the name of a scanner used through AirScan starts; SANE has no driver called so.
const IN_NETWORK: &str = "lectoscan-escl:";

impl SaneScanner {
    /// The network scanner at `address` with the lasting ID `id` (empty when it has none).
    pub fn in_network(address: &str, id: &str, label: &str) -> SaneScanner {
        SaneScanner {
            name: format!("{IN_NETWORK}{address}#{id}"),
            label: label.to_owned(),
        }
    }

    /// Address and ID of a scanner used through AirScan, `None` for one SANE lists.
    pub fn network(&self) -> Option<(&str, &str)> {
        let rest = self.name.strip_prefix(IN_NETWORK)?;
        Some(rest.rsplit_once('#').unwrap_or((rest, "")))
    }
}

fn read_sane<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<SaneScanner>, D::Error> {
    let v = serde_json::Value::deserialize(d)?;
    Ok(serde_json::from_value(v)
        .ok()
        .filter(|s: &SaneScanner| !s.name.is_empty()))
}

/// Scanning from phones, Macs and other computers through Lectoscan (crate `lectoscan-escl`). It
/// has no password, so it is off until switched on. Kept apart from [`Automation`]: a value one
/// version cannot read must not take the other's settings with it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AirScan {
    /// Whether the scanner is offered.
    pub on: bool,
    /// The port; 0: the usual one, or a free one when that is taken.
    pub port: u16,
}

impl Default for Settings {
    fn default() -> Self {
        // Windows: USERPROFILE first, so a test environment can redirect it
        #[cfg(windows)]
        let docs = std::env::var_os("USERPROFILE")
            .map(|h| PathBuf::from(h).join("Documents"))
            .or_else(dirs::document_dir);
        #[cfg(not(windows))]
        let docs = dirs::document_dir().or_else(dirs::home_dir);
        let docs = docs
            .map(|d| d.join("Scans"))
            .unwrap_or_else(|| PathBuf::from("Scans"));
        Settings {
            folder: docs,
            name_pattern: "{datum} Scan {nr}".into(),
            after_button: AfterButton::SmallWindow,
            autostart: false,
            dpi: 300,
            color: true,
            duplex: true,
            crop: true,
            auto_rotate: true,
            ocr: true,
            recent_folders: Vec::new(),
            favorite_folders: Vec::new(),
            drop_blank: true,
            update_check: true,
            language: Language::Auto,
            appearance: Appearance::Black,
            accent: String::new(),
            profiles: Vec::new(),
            profile: String::new(),
            panel_profiles: true,
            scanner_folders: Vec::new(),
            ocr_languages: Vec::new(),
            ocr_engine: OcrEngine::default(),
            automation: Automation::default(),
            push: crate::push::Push::default(),
            airscan: AirScan::default(),
            sane: None,
            sane_paper: SanePaper::default(),
            use_scanner: String::new(),
            continue_timeout_secs: crate::feeder::DEFAULT_CONTINUE_SECS,
            paper_settle_secs: crate::feeder::DEFAULT_SETTLE_SECS,
            notify_saved: true,
            scan_hotkey: false,
            scan_hotkey_keys: crate::hotkey::DEFAULT.into(),
            raw_keep: false,
            raw_days: 30,
            raw_limit_mb: 1000,
            glass_check: false,
        }
    }
}

const FILE: &str = "settings.json";
/// The settings before the last change, for when [`FILE`] cannot be read.
const PREVIOUS: &str = "settings.previous.json";
/// A [`FILE`] that could not be read, to look at.
const BROKEN: &str = "settings.broken.json";

fn parse_object(text: &[u8]) -> Option<Map<String, Value>> {
    match serde_json::from_slice(text).ok()? {
        Value::Object(m) => Some(m),
        _ => None,
    }
}

/// The settings as a JSON object: the file, or the state before the last change when it is there
/// but broken.
fn read_object(dir: &Path) -> Option<Map<String, Value>> {
    let text = std::fs::read(dir.join(FILE)).ok()?;
    parse_object(&text).or_else(|| parse_object(&std::fs::read(dir.join(PREVIOUS)).ok()?))
}

/// Writes `name` in `dir` through a temporary file: it is always a whole one, the old or the new.
fn write_whole(dir: &Path, name: &str, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write as _;
    let to = dir.join(name);
    let tmp = to.with_extension("tmp");
    let write = || {
        let mut f = std::fs::File::create(&tmp)?;
        // who may read it stays as it was
        if let Ok(m) = std::fs::metadata(dir.join(FILE)) {
            let _ = f.set_permissions(m.permissions());
        }
        f.write_all(data)?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, &to)
    };
    write().or_else(|_| {
        // a file mounted on its own (Docker) or held open cannot be replaced
        let _ = std::fs::remove_file(&tmp);
        std::fs::write(&to, data)
    })
}

fn as_object<T: Serialize>(v: &T) -> Map<String, Value> {
    match serde_json::to_value(v) {
        Ok(Value::Object(m)) => m,
        _ => Map::new(),
    }
}

/// Whether `value` is a valid `key` of a `T`: put into `base` it still reads as a `T`.
fn readable<T: DeserializeOwned>(base: &Map<String, Value>, key: &str, value: &Value) -> bool {
    let mut trial = base.clone();
    trial.insert(key.to_owned(), value.clone());
    serde_json::from_value::<T>(Value::Object(trial)).is_ok()
}

/// `file` read value by value into a `T`: what cannot be read keeps the default.
fn read_values<T: DeserializeOwned + Serialize + Default>(file: &Map<String, Value>) -> T {
    let mut merged = as_object(&T::default());
    for (key, value) in file {
        if merged.contains_key(key) && readable::<T>(&merged, key, value) {
            merged.insert(key.clone(), value.clone());
        }
    }
    serde_json::from_value(Value::Object(merged)).unwrap_or_default()
}

/// Writes `ours` over `out`, keeping keys `out` has and `T` does not know, and values `T` could
/// not read that were not changed (ours is still the default).
fn write_values<T: DeserializeOwned + Serialize + Default>(
    out: &mut Map<String, Value>,
    ours: &Map<String, Value>,
) {
    let defaults = as_object(&T::default());
    for (key, value) in ours {
        let keep_newer = out.get(key).is_some_and(|old| {
            !readable::<T>(&defaults, key, old) && defaults.get(key) == Some(value)
        });
        if !keep_newer {
            out.insert(key.clone(), value.clone());
        }
    }
}

/// Profiles from the file, each read value by value (a profile of a newer version keeps what
/// this version can read). Entries that are no object are skipped.
fn read_profiles(value: &Value) -> Vec<Profile> {
    value
        .as_array()
        .map(|list| {
            list.iter()
                .filter_map(Value::as_object)
                .map(read_values::<Profile>)
                .collect()
        })
        .unwrap_or_default()
}

/// Our profiles for the file: each written over the stored profile with the same id, so values a
/// newer version added to a profile survive.
fn write_profiles(old: Option<&Value>, ours: &[Profile]) -> Value {
    let stored: Vec<&Map<String, Value>> = old
        .and_then(Value::as_array)
        .map(|l| l.iter().filter_map(Value::as_object).collect())
        .unwrap_or_default();
    Value::Array(
        ours.iter()
            .map(|p| {
                let mut out = stored
                    .iter()
                    .find(|o| o.get("id").and_then(Value::as_str) == Some(p.id.as_str()))
                    .map(|o| (*o).clone())
                    .unwrap_or_default();
                write_values::<Profile>(&mut out, &as_object(p));
                Value::Object(out)
            })
            .collect(),
    )
}

impl Settings {
    /// Reads `settings.json` from `dir`, value by value: what this version cannot read (a choice
    /// added by a newer version, a broken value) keeps its default, everything else is kept. A
    /// missing file gives the defaults, a broken one the state before the last change. An update
    /// must never lose the user's settings.
    ///
    /// The scan values win over the active profile: an older version may have changed them
    /// after a downgrade, and it knows nothing of profiles.
    pub fn load(dir: &Path) -> Settings {
        let Some(mut file) = read_object(dir) else {
            let mut s = Settings::default();
            if !dir.join(FILE).exists() {
                // a new installation; one that ran before keeps the look it had
                s.appearance = Appearance::System;
            }
            return s;
        };
        let profiles = file.remove("profiles").map(|v| read_profiles(&v));
        let mut s: Settings = read_values(&file);
        if let Some(list) = profiles {
            s.profiles = list;
        }
        // targets of a version without them, or a main folder an older version changed
        for p in &mut s.profiles {
            p.fix_targets();
        }
        if s.active().is_some() {
            s.sync_active();
        } else if let Some(first) = s.profiles.first().map(|p| p.id.clone()) {
            s.select(&first);
        }
        s
    }

    /// Writes `settings.json` into `dir` (creates it). What a newer version stored stays: keys
    /// this version does not know, and values it could not read and the user has not changed.
    pub fn save(&self, dir: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(dir)?;
        let mut ours = as_object(self);
        ours.remove("profiles");
        let mut out = read_object(dir).unwrap_or_default();
        write_values::<Settings>(&mut out, &ours);
        let profiles = write_profiles(out.get("profiles"), &self.profiles);
        out.insert("profiles".to_owned(), profiles);
        let json =
            serde_json::to_string_pretty(&Value::Object(out)).map_err(std::io::Error::other)?;
        if let Ok(now) = std::fs::read(dir.join(FILE)) {
            if now == json.as_bytes() {
                return Ok(());
            }
            // the next start may need it; a failure here must not stop the change
            let keep = match parse_object(&now) {
                Some(_) => PREVIOUS,
                None => BROKEN,
            };
            let _ = write_whole(dir, keep, &now);
        }
        write_whole(dir, FILE, json.as_bytes())
    }

    /// The active profile (`None` only while there are no profiles).
    pub fn active(&self) -> Option<&Profile> {
        self.profiles.iter().find(|p| p.id == self.profile)
    }

    /// The colour mode of a scan: the active profile's, with the colour switch of the scan
    /// values (see [`ColorMode::with_colour`]); without profiles colour or grey.
    pub fn color_mode(&self) -> ColorMode {
        let plain = if self.color {
            ColorMode::Color
        } else {
            ColorMode::Gray
        };
        self.active()
            .map_or(plain, |p| p.color.with_colour(self.color))
    }

    /// What scans are saved as: the active profile's format, PDF without profiles.
    pub fn format(&self) -> Format {
        self.active().map_or(Format::Pdf, |p| p.format)
    }

    /// Fills an empty profile list with the former quick choices (see [`defaults_from`];
    /// `names` in the user's language) and makes sure one is active: an active id that names no
    /// profile becomes the first one. Returns whether the list was empty.
    pub fn ensure_profiles(&mut self, names: [&str; 4]) -> bool {
        let empty = self.profiles.is_empty();
        if empty {
            self.profiles = defaults_from(self, names);
        }
        if empty || self.active().is_none() {
            // the first default matches the scan values; selecting makes the mirror exact
            let first = self
                .profiles
                .first()
                .map(|p| p.id.clone())
                .unwrap_or_default();
            self.select(&first);
        }
        empty
    }

    /// Sets what each profile is for where that was never chosen (see [`derive_uses`]). When no
    /// profile had it yet (settings of a version without the automatic profile, or the first
    /// profiles), the automatic profile named `name` is added at the end of the list, once:
    /// deleted later, it does not come back. Returns whether anything changed.
    pub fn ensure_automatic(&mut self, name: &str) -> bool {
        let first_time =
            !self.profiles.is_empty() && self.profiles.iter().all(|p| p.use_for.is_none());
        let mut changed = derive_uses(&mut self.profiles);
        if first_time && !self.profiles.iter().any(|p| p.automatic) {
            self.profiles.push(Profile::new_automatic(name));
            changed = true;
        }
        changed
    }

    /// Makes the profile `id` the active one and copies it into the scan values. `false` (and
    /// nothing changes) if there is no such profile.
    pub fn select(&mut self, id: &str) -> bool {
        let Some(p) = self.profiles.iter().find(|p| p.id == id).cloned() else {
            return false;
        };
        self.profile = p.id;
        self.folder = p.folder;
        self.name_pattern = p.name_pattern;
        self.dpi = p.dpi;
        self.color = p.color.is_colour();
        self.duplex = p.duplex;
        self.ocr = p.ocr;
        self.drop_blank = p.drop_blank;
        self.auto_rotate = p.auto_rotate;
        self.crop = p.crop;
        true
    }

    /// Copies the scan values back into the active profile (after they were changed directly,
    /// e.g. the switches beside the document). The format stays the profile's own. The
    /// automatic profile keeps the values it always scans with (see
    /// [`Profile::fix_automatic`]), and so do the scan values.
    pub fn sync_active(&mut self) {
        let s = self.clone();
        let mut fixed = None;
        if let Some(p) = self.profiles.iter_mut().find(|p| p.id == s.profile) {
            p.folder = s.folder;
            p.name_pattern = s.name_pattern;
            p.dpi = s.dpi;
            p.color = p.color.with_colour(s.color);
            p.duplex = s.duplex;
            p.ocr = s.ocr;
            p.drop_blank = s.drop_blank;
            p.auto_rotate = s.auto_rotate;
            p.crop = s.crop;
            // the folder of the scan values is the main folder; the other targets stay
            p.fix_targets();
            if p.automatic {
                p.fix_automatic();
                fixed = Some((p.dpi, p.color.is_colour(), p.duplex, p.crop, p.auto_rotate));
            }
        }
        if let Some((dpi, color, duplex, crop, auto_rotate)) = fixed {
            self.dpi = dpi;
            self.color = color;
            self.duplex = duplex;
            self.crop = crop;
            self.auto_rotate = auto_rotate;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scanner_to_use_is_understood() {
        let of = UseScanner::of;
        assert_eq!(of(""), UseScanner::First);
        assert_eq!(of("wifi"), UseScanner::Wifi(None));
        assert_eq!(of("wifi:A1B2"), UseScanner::Wifi(Some("A1B2".into())));
        assert_eq!(
            of("usb:ScanSnap iX500"),
            UseScanner::Usb("ScanSnap iX500".into())
        );
        for nonsense in ["wifi:", "usb:", "usb", "x:y"] {
            assert_eq!(of(nonsense), UseScanner::First, "{nonsense}");
        }
    }

    #[test]
    fn defaults_are_sensible() {
        let s = Settings::default();
        assert_eq!(s.name_pattern, "{datum} Scan {nr}");
        assert_eq!(s.after_button, AfterButton::SmallWindow);
        assert_eq!(s.dpi, 300);
        assert!(s.duplex);
        assert!(!s.autostart);
        assert!(s.crop);
        assert!(s.auto_rotate);
        assert!(s.ocr);
        assert!(s.color);
        assert!(s.drop_blank);
        assert!(s.update_check);
        assert_eq!(s.language, Language::Auto);
        assert_eq!(s.appearance, Appearance::Black);
        assert!(s.panel_profiles);
        // the scan shortcut is off, with Ctrl+Alt+S ready
        assert!(!s.scan_hotkey);
        assert_eq!(s.scan_hotkey_keys, "Ctrl+Alt+S");
    }

    fn dir(tag: &str) -> PathBuf {
        let d =
            std::env::temp_dir().join(format!("lectoscan-settings-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn a_half_written_file_costs_no_profile() {
        let d = dir("half");
        let mut s = Settings {
            folder: "one".into(),
            ..Default::default()
        };
        s.save(&d).unwrap();
        s.folder = "two".into();
        s.save(&d).unwrap();
        // the power went while an older version wrote, or the disk is damaged
        for broken in ["{\"folder\": \"thr", ""] {
            std::fs::write(d.join("settings.json"), broken).unwrap();
            let read = Settings::load(&d);
            assert_eq!(
                read.folder,
                Path::new("one"),
                "the state before the last change"
            );
            assert_eq!(read.profiles, {
                let mut p = s.profiles.clone();
                p.iter_mut().for_each(|p| p.folder = read.folder.clone());
                p
            });
            // the next change keeps them, and the broken file to look at
            read.save(&d).unwrap();
            assert_eq!(Settings::load(&d).folder, Path::new("one"));
            let kept = std::fs::read_to_string(d.join("settings.broken.json"));
            assert_eq!(kept.unwrap(), broken);
        }
        // deleted by the user: a fresh start
        std::fs::remove_file(d.join("settings.json")).unwrap();
        assert_eq!(Settings::load(&d), fresh());
        let left = std::fs::read_dir(&d).unwrap();
        assert!(
            !left
                .flatten()
                .any(|e| e.path().extension().is_some_and(|x| x == "tmp"))
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    #[cfg(unix)]
    #[test]
    fn who_may_read_the_file_stays_as_it_was() {
        use std::os::unix::fs::PermissionsExt as _;
        let d = dir("mode");
        Settings::default().save(&d).unwrap();
        let file = d.join("settings.json");
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
        // a change: the same settings again are not written
        let changed = Settings {
            dpi: 600,
            ..Default::default()
        };
        changed.save(&d).unwrap();
        for f in ["settings.json", "settings.previous.json"] {
            let mode = std::fs::metadata(d.join(f)).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600, "{f}");
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_network_scanner_of_another_maker_is_kept_beside_sanes() {
        let s = SaneScanner::in_network("http://192.0.2.7:80/eSCL", "ab-1", "Made-up Jet");
        assert_eq!(s.network(), Some(("http://192.0.2.7:80/eSCL", "ab-1")));
        let s = SaneScanner::in_network("http://192.0.2.7:80/eSCL", "", "Made-up Jet");
        assert_eq!(s.network(), Some(("http://192.0.2.7:80/eSCL", "")));
        let sane = SaneScanner {
            name: "airscan:e0:Made-up#Jet".into(),
            label: "Made-up Jet".into(),
        };
        assert_eq!(sane.network(), None);
    }

    #[test]
    fn airscan_is_off_until_switched_on() {
        assert_eq!(Settings::default().airscan, AirScan { on: false, port: 0 });
        let d = dir("airscan");
        let read = |text: &str| {
            std::fs::write(d.join("settings.json"), text).unwrap();
            Settings::load(&d)
        };
        // a version without it; the neighbours stay
        let s = read(r#"{"dpi": 600, "automation": {"api": true, "api_port": 9000}}"#);
        assert!(!s.airscan.on);
        assert!(s.automation.api);
        // a newer version's or a broken value: off, and nothing else suffers
        for v in [
            r#""everyone""#,
            r#"{"on": "maybe"}"#,
            r#"{"on": true, "port": 70000}"#,
            "null",
        ] {
            let s = read(&format!(
                r#"{{"dpi": 600, "automation": {{"api": true}}, "airscan": {v}}}"#
            ));
            assert_eq!(s.airscan, AirScan::default(), "{v}");
            assert!(s.automation.api && s.dpi == 600, "{v}");
        }
        // what a newer version adds to it does not switch it off
        let s = read(r#"{"airscan": {"on": true, "port": 8090, "password": "x"}}"#);
        assert_eq!(
            s.airscan,
            AirScan {
                on: true,
                port: 8090
            }
        );
        s.save(&d).unwrap();
        assert_eq!(Settings::load(&d).airscan, s.airscan);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn settings_written_by_0_1_0_still_load() {
        // exactly what version 0.1.0 wrote: an update must keep every value
        let d = dir("v010");
        let old = r#"{
  "folder": "D:\\Scans",
  "name_pattern": "{datum} Brief {nr}",
  "after_button": "save_directly",
  "autostart": true,
  "dpi": 600,
  "color": false,
  "duplex": false,
  "crop": false,
  "auto_rotate": false,
  "ocr": false,
  "recent_folders": ["E:\\Archiv"],
  "drop_blank": false
}"#;
        std::fs::write(d.join("settings.json"), old).unwrap();
        let s = Settings::load(&d);
        assert_eq!(s.folder, PathBuf::from(r"D:\Scans"));
        assert_eq!(s.name_pattern, "{datum} Brief {nr}");
        assert_eq!(s.after_button, AfterButton::SaveDirectly);
        assert!(s.autostart);
        assert_eq!(s.dpi, 600);
        assert!(!s.color && !s.duplex && !s.crop && !s.auto_rotate && !s.ocr && !s.drop_blank);
        assert_eq!(s.recent_folders, vec![PathBuf::from(r"E:\Archiv")]);
        // added later: their defaults
        assert!(s.update_check);
        assert_eq!(s.language, Language::Auto);
        assert_eq!(s.appearance, Appearance::Black, "an update changes no look");
        assert!(s.panel_profiles);
        assert!(s.ocr_languages.is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn one_value_it_cannot_read_costs_only_that_value() {
        // e.g. after going back to an older version: a choice it does not know yet
        let d = dir("partial");
        std::fs::write(
            d.join("settings.json"),
            r#"{"after_button": "something_new", "dpi": "viel", "name_pattern": "Post {nr}", "ocr": false}"#,
        )
        .unwrap();
        let s = Settings::load(&d);
        assert_eq!(s.after_button, AfterButton::SmallWindow);
        assert_eq!(s.dpi, 300);
        assert_eq!(s.name_pattern, "Post {nr}");
        assert!(!s.ocr);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn values_of_a_newer_version_survive_saving() {
        // an older version saving must not wipe what a newer one stored
        let d = dir("future");
        std::fs::write(
            d.join("settings.json"),
            r#"{"dpi": 600, "after_button": "something_new", "future_option": {"a": 1}}"#,
        )
        .unwrap();
        let mut s = Settings::load(&d);
        s.ocr = false;
        s.save(&d).unwrap();
        let text = std::fs::read_to_string(d.join("settings.json")).unwrap();
        let v: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v["future_option"], serde_json::json!({"a": 1}));
        assert_eq!(v["after_button"], "something_new");
        assert_eq!(v["dpi"], 600);
        assert_eq!(v["ocr"], false);
        // and loading it again gives what was saved
        assert_eq!(Settings::load(&d), s);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn language_is_read_and_a_strange_one_keeps_auto() {
        let d = dir("lang");
        std::fs::write(d.join("settings.json"), r#"{"language": "en", "dpi": 600}"#).unwrap();
        let s = Settings::load(&d);
        assert_eq!(s.language, Language::En);
        assert_eq!(s.language.resolve(), Lang::En);
        assert_eq!(s.dpi, 600);
        std::fs::write(d.join("settings.json"), r#"{"language": "de"}"#).unwrap();
        assert_eq!(Settings::load(&d).language.resolve(), Lang::De);
        // a language a newer version added: auto, the rest stays
        std::fs::write(
            d.join("settings.json"),
            r#"{"language": "xx", "ocr": false}"#,
        )
        .unwrap();
        let s = Settings::load(&d);
        assert_eq!(s.language, Language::Auto);
        assert!(!s.ocr);
        // and it survives saving unchanged
        s.save(&d).unwrap();
        let v: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(d.join("settings.json")).unwrap())
                .unwrap();
        assert_eq!(v["language"], "xx");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_appearance_is_stored_by_name_and_a_strange_one_is_black() {
        let d = dir("appearance");
        for a in Appearance::ALL {
            let s = Settings {
                appearance: a,
                ..Settings::default()
            };
            s.save(&d).unwrap();
            let text = std::fs::read_to_string(d.join("settings.json")).unwrap();
            let v: serde_json::Value = serde_json::from_str(&text).unwrap();
            assert_eq!(v["appearance"], a.id());
            assert_eq!(Settings::load(&d), s);
        }
        // one a newer version added: black, the rest stays
        std::fs::write(
            d.join("settings.json"),
            r#"{"appearance": "sepia", "dpi": 600}"#,
        )
        .unwrap();
        let s = Settings::load(&d);
        assert_eq!(s.appearance, Appearance::Black);
        assert_eq!(s.dpi, 600);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn an_accent_is_a_colour_or_none() {
        let read = |v: &str| {
            let s: Settings =
                serde_json::from_str(&format!(r#"{{"accent": {v}, "dpi": 600}}"#)).unwrap();
            assert_eq!(s.dpi, 600);
            s.accent
        };
        assert_eq!(Settings::default().accent, "");
        assert_eq!(read("\"#EC4899\""), "#ec4899");
        for bad in [
            "\"\"",
            "\"red\"",
            "\"#fff\"",
            "\"#12345g\"",
            "\"';alert(1)//\"",
            "7",
            "null",
        ] {
            assert_eq!(read(bad), "", "{bad}");
        }
        for a in accents() {
            assert_eq!(read(&format!("\"{}\"", a.colour)), a.colour);
        }
    }

    #[test]
    fn save_and_load_round_trip() {
        let dir = std::env::temp_dir().join(format!("lectoscan-settings-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let s = Settings {
            dpi: 600,
            after_button: AfterButton::SaveDirectly,
            color: false,
            drop_blank: false,
            ocr_languages: vec!["fr-FR".into(), "de-DE".into()],
            ..Settings::default()
        };
        s.save(&dir).unwrap();
        assert_eq!(Settings::load(&dir), s);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ocr_languages_are_automatic_until_chosen() {
        let d = dir("ocrlang");
        assert!(Settings::default().ocr_languages.is_empty());
        std::fs::write(
            d.join("settings.json"),
            r#"{"ocr_languages": ["deu", "fra"], "dpi": 600}"#,
        )
        .unwrap();
        assert_eq!(Settings::load(&d).ocr_languages, ["deu", "fra"]);
        // something else in its place: automatic, the rest stays
        std::fs::write(
            d.join("settings.json"),
            r#"{"ocr_languages": "deu", "dpi": 600}"#,
        )
        .unwrap();
        let s = Settings::load(&d);
        assert!(s.ocr_languages.is_empty());
        assert_eq!(s.dpi, 600);
        let _ = std::fs::remove_dir_all(&d);
    }

    const NAMES: [&str; 4] = ["Dokument", "Grau", "Foto", "Einseitig"];

    #[test]
    fn settings_of_0_1_0_get_the_four_default_profiles() {
        let d = dir("v010profiles");
        std::fs::write(
            d.join("settings.json"),
            r#"{"folder": "D:\\Scans", "name_pattern": "{datum} Brief {nr}", "dpi": 300,
                "color": false, "duplex": true, "crop": false, "auto_rotate": false,
                "ocr": false, "drop_blank": false}"#,
        )
        .unwrap();
        let mut s = Settings::load(&d);
        let flat = s.clone();
        assert!(s.ensure_profiles(NAMES));
        let names: Vec<&str> = s.profiles.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["Grau", "Dokument", "Foto", "Einseitig"]);
        // the active one is the grey one the user scanned with, and the flat values stay
        let active = s.active().unwrap();
        assert_eq!(active.name, "Grau");
        assert_eq!(active.folder, PathBuf::from(r"D:\Scans"));
        assert_eq!(active.name_pattern, "{datum} Brief {nr}");
        assert!(!active.ocr && !active.crop && !active.auto_rotate && !active.drop_blank);
        let unchanged = Settings {
            profiles: s.profiles.clone(),
            profile: s.profile.clone(),
            ..flat
        };
        assert_eq!(s, unchanged);
        // a second call changes nothing
        assert!(!s.ensure_profiles(NAMES));
        assert_eq!(s, unchanged);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn profiles_and_the_active_one_survive_a_round_trip() {
        let d = dir("profiles");
        let mut s = Settings::default();
        s.ensure_profiles(NAMES);
        let photo = s.profiles[2].id.clone();
        assert!(s.select(&photo));
        s.profiles[2].format = Format::Jpeg;
        s.save(&d).unwrap();
        let back = Settings::load(&d);
        assert_eq!(back, s);
        assert_eq!(back.profile, photo);
        assert_eq!(back.dpi, 600);
        assert_eq!(back.format(), Format::Jpeg);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn select_copies_and_sync_active_writes_back() {
        let mut s = Settings::default();
        s.ensure_profiles(NAMES);
        let grey = s.profiles[1].id.clone();
        assert!(s.select(&grey));
        assert_eq!(s.profile, grey);
        assert!(!s.color);
        assert_eq!(s.dpi, 300);
        assert!(!s.select("no-such-id"));
        assert_eq!(s.profile, grey);
        // a switch beside the document changes the scan value: it goes into the active profile
        s.ocr = false;
        s.folder = PathBuf::from("/elsewhere");
        s.sync_active();
        let p = s.active().unwrap();
        assert!(!p.ocr);
        assert_eq!(p.folder, PathBuf::from("/elsewhere"));
        // only the active one
        assert!(s.profiles[0].ocr);
    }

    #[test]
    fn scan_values_changed_by_an_older_version_win_over_the_active_profile() {
        // after a downgrade the older version changed `dpi` and kept the profile keys
        let d = dir("downgrade");
        let mut s = Settings::default();
        s.ensure_profiles(NAMES);
        s.save(&d).unwrap();
        let mut v: Value =
            serde_json::from_str(&std::fs::read_to_string(d.join("settings.json")).unwrap())
                .unwrap();
        v["dpi"] = 150.into();
        std::fs::write(d.join("settings.json"), v.to_string()).unwrap();
        let back = Settings::load(&d);
        assert_eq!(back.dpi, 150);
        assert_eq!(back.active().unwrap().dpi, 150);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn an_active_id_without_profile_selects_the_first() {
        let mut s = Settings::default();
        s.ensure_profiles(NAMES);
        s.profile = "gone".into();
        s.dpi = 150;
        s.ensure_profiles(NAMES);
        assert_eq!(s.profile, s.profiles[0].id);
        assert_eq!(s.dpi, 300);
    }

    #[test]
    fn a_profile_of_a_newer_version_is_kept_with_its_new_values() {
        let d = dir("newerprofile");
        std::fs::write(
            d.join("settings.json"),
            r#"{"dpi": 150, "profile": "p2", "profiles": [
                {"id": "p1", "name": "Brief", "dpi": 300},
                {"id": "p2", "name": "Fax", "dpi": 150, "format": "tiff", "staple": true}
            ]}"#,
        )
        .unwrap();
        let mut s = Settings::load(&d);
        assert_eq!(s.profiles.len(), 2);
        assert_eq!(s.profile, "p2");
        let fax = s.active().unwrap();
        assert_eq!((fax.name.as_str(), fax.dpi), ("Fax", 150));
        // a format this version does not know: PDF here, but kept in the file
        assert_eq!(fax.format, Format::Pdf);
        assert_eq!(s.dpi, 150);
        s.ocr = false;
        s.sync_active();
        s.save(&d).unwrap();
        let v: Value =
            serde_json::from_str(&std::fs::read_to_string(d.join("settings.json")).unwrap())
                .unwrap();
        assert_eq!(v["profiles"][1]["staple"], true);
        assert_eq!(v["profiles"][1]["format"], "tiff");
        assert_eq!(v["profiles"][1]["ocr"], false);
        assert_eq!(v["profiles"][0]["name"], "Brief");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn pdf_protection_loads_value_by_value() {
        use crate::profiles::PdfProtection;
        let d = dir("protection");
        std::fs::write(
            d.join("settings.json"),
            r#"{"profile": "p1", "profiles": [
                {"id": "p1", "name": "Bank", "pdf_protection": "password"},
                {"id": "p2", "name": "Alt"},
                {"id": "p3", "name": "Neu", "pdf_protection": "certificate", "dpi": 600}
            ]}"#,
        )
        .unwrap();
        let s = Settings::load(&d);
        let p: Vec<PdfProtection> = s.profiles.iter().map(|p| p.pdf_protection).collect();
        assert_eq!(
            p,
            [
                PdfProtection::Password,
                PdfProtection::Archive,
                PdfProtection::Archive
            ]
        );
        assert_eq!(
            s.profiles[2].dpi, 600,
            "an unknown choice costs only itself"
        );
        // the newer version's choice stays in the file
        s.save(&d).unwrap();
        let v: Value =
            serde_json::from_str(&std::fs::read_to_string(d.join("settings.json")).unwrap())
                .unwrap();
        assert_eq!(v["profiles"][0]["pdf_protection"], "password");
        assert_eq!(v["profiles"][1]["pdf_protection"], "archive");
        assert_eq!(v["profiles"][2]["pdf_protection"], "certificate");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn automatic_and_black_and_white_colour_load_and_unknown_ones_stay_in_the_file() {
        let d = dir("colour-modes");
        std::fs::write(
            d.join("settings.json"),
            r#"{"profile": "p1", "profiles": [
                {"id": "p1", "name": "Post", "color": "auto"},
                {"id": "p2", "name": "Akten", "color": "black_white"},
                {"id": "p3", "name": "Neu", "color": "sepia", "dpi": 600}
            ]}"#,
        )
        .unwrap();
        let s = Settings::load(&d);
        let modes: Vec<ColorMode> = s.profiles.iter().map(|p| p.color).collect();
        assert_eq!(
            modes,
            [ColorMode::Auto, ColorMode::BlackWhite, ColorMode::Color]
        );
        assert_eq!(s.profiles[2].dpi, 600, "an unknown mode costs only itself");
        // the scanner scans colour for both; the profile keeps its mode through the scan values
        assert!(s.color);
        assert_eq!(s.color_mode(), ColorMode::Auto);
        let mut grey = s.clone();
        grey.color = false;
        assert_eq!(grey.color_mode(), ColorMode::Gray);
        s.save(&d).unwrap();
        let again = Settings::load(&d);
        assert_eq!(again.profiles[0].color, ColorMode::Auto);
        assert_eq!(again.profiles[1].color, ColorMode::BlackWhite);
        let v: Value =
            serde_json::from_str(&std::fs::read_to_string(d.join("settings.json")).unwrap())
                .unwrap();
        assert_eq!(v["profiles"][0]["color"], "auto");
        assert_eq!(v["profiles"][1]["color"], "black_white");
        assert_eq!(
            v["profiles"][2]["color"], "sepia",
            "a newer version's mode stays"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_colour_switch_keeps_the_automatic_and_black_and_white_mode() {
        use ColorMode::*;
        assert_eq!(Auto.with_colour(true), Auto);
        assert_eq!(BlackWhite.with_colour(true), BlackWhite);
        assert_eq!(Gray.with_colour(true), Color);
        assert_eq!(Auto.with_colour(false), Gray);
        assert_eq!(Color.with_colour(false), Gray);
        assert!(Auto.is_colour() && BlackWhite.is_colour() && !Gray.is_colour());
    }

    #[test]
    fn panel_ids_and_the_panel_switch_load_value_by_value() {
        let d = dir("panel");
        std::fs::write(
            d.join("settings.json"),
            r#"{"panel_profiles": false, "profile": "p1", "profiles": [
                {"id": "p1", "name": "Brief", "panel_id": "99998888777766665555444433332222"},
                {"id": "p2", "name": "Alt"},
                {"id": "p3", "name": "Kaputt", "panel_id": 17, "dpi": 600}
            ]}"#,
        )
        .unwrap();
        let s = Settings::load(&d);
        assert!(!s.panel_profiles);
        let ids: Vec<&str> = s.profiles.iter().map(|p| p.panel_id.as_str()).collect();
        assert_eq!(ids, ["99998888777766665555444433332222", "", ""]);
        assert_eq!(
            s.profiles[2].dpi, 600,
            "a broken panel ID costs only that value"
        );
        s.save(&d).unwrap();
        assert_eq!(Settings::load(&d), s);
        // not a boolean: the default (on)
        std::fs::write(d.join("settings.json"), r#"{"panel_profiles": "ja"}"#).unwrap();
        assert!(Settings::load(&d).panel_profiles);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn panel_icons_load_value_by_value() {
        let d = dir("icon");
        std::fs::write(
            d.join("settings.json"),
            r#"{"profile": "p1", "profiles": [
                {"id": "p1", "name": "Belege", "panel_icon": 24},
                {"id": "p2", "name": "Alt"},
                {"id": "p3", "name": "Kaputt", "panel_icon": "foto", "dpi": 600},
                {"id": "p4", "name": "Zu gross", "panel_icon": 70000}
            ]}"#,
        )
        .unwrap();
        let s = Settings::load(&d);
        let icons: Vec<u16> = s.profiles.iter().map(|p| p.panel_icon).collect();
        assert_eq!(
            icons,
            [24, 7, 7, 7],
            "missing or unreadable: the document icon"
        );
        assert_eq!(
            s.profiles[2].dpi, 600,
            "a broken icon costs only that value"
        );
        s.save(&d).unwrap();
        assert_eq!(Settings::load(&d), s);
        let v: Value =
            serde_json::from_str(&std::fs::read_to_string(d.join("settings.json")).unwrap())
                .unwrap();
        assert_eq!(v["profiles"][0]["panel_icon"], 24);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// The settings of a new installation: the defaults, with the look of the system.
    fn fresh() -> Settings {
        Settings {
            appearance: Appearance::System,
            ..Settings::default()
        }
    }

    #[test]
    fn missing_or_broken_file_gives_defaults() {
        let dir =
            std::env::temp_dir().join(format!("lectoscan-settings-bad-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(Settings::load(&dir), fresh());
        std::fs::create_dir_all(&dir).unwrap();
        // it ran before: it keeps the look it had
        std::fs::write(dir.join("settings.json"), "{kaputt").unwrap();
        assert_eq!(Settings::load(&dir), Settings::default());
        std::fs::write(dir.join("settings.json"), "{}").unwrap();
        assert_eq!(Settings::load(&dir).appearance, Appearance::Black);
        // unknown or missing fields keep defaults (older files without `ocr` get it switched on)
        std::fs::write(dir.join("settings.json"), r#"{"dpi":150,"neu":1}"#).unwrap();
        assert_eq!(Settings::load(&dir).dpi, 150);
        assert!(Settings::load(&dir).ocr);
        // files from before grey and blank pages keep colour and drop blank pages
        assert!(Settings::load(&dir).color);
        assert!(Settings::load(&dir).drop_blank);
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn older_settings_get_the_automatic_profile_last_and_uses_by_icon_once() {
        let d = dir("automatic");
        std::fs::write(
            d.join("settings.json"),
            r#"{"profile": "p1", "profiles": [
                {"id": "p1", "name": "Briefe", "folder": "/post", "name_pattern": "Brief {nr}"},
                {"id": "p2", "name": "Karten", "panel_icon": 2},
                {"id": "p3", "name": "Bons", "panel_icon": 24},
                {"id": "p4", "name": "Bilder", "panel_icon": 12}
            ]}"#,
        )
        .unwrap();
        let mut s = Settings::load(&d);
        let before = s.clone();
        assert!(s.ensure_automatic("Automatisch"));
        assert_eq!(s.profiles.len(), 5);
        let auto = &s.profiles[4];
        assert!(auto.automatic);
        assert_eq!(auto.name, "Automatisch");
        use crate::profiles::UseFor::*;
        let uses: Vec<_> = s.profiles.iter().map(|p| p.use_for).collect();
        assert_eq!(
            uses,
            [
                Some(Documents),
                Some(Cards),
                Some(Receipts),
                Some(Photos),
                Some(Nothing)
            ]
        );
        // names, folders and patterns stay, the active one too
        for (a, b) in s.profiles.iter().zip(&before.profiles) {
            assert_eq!(
                (&a.name, &a.folder, &a.name_pattern),
                (&b.name, &b.folder, &b.name_pattern)
            );
        }
        assert_eq!(s.profile, "p1");
        // once: deleted, it does not come back
        s.save(&d).unwrap();
        let mut s = Settings::load(&d);
        assert!(!s.ensure_automatic("Automatisch"));
        s.profiles.pop();
        assert!(!s.ensure_automatic("Automatisch"));
        assert!(s.profiles.iter().all(|p| !p.automatic));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn targets_come_from_older_settings_and_older_versions_keep_the_main_folder() {
        use crate::profiles::{Destination, SaveTarget};
        let d = dir("targets");
        // a version without targets: the folder and where the PDFs go
        std::fs::write(
            d.join("settings.json"),
            r#"{"folder": "/post", "profile": "p1", "profiles": [
                {"id": "p1", "name": "Briefe", "folder": "/post", "destination": "both",
                 "paperless_url": "https://paperless.example"},
                {"id": "p2", "name": "Fotos", "folder": "/bilder"}
            ]}"#,
        )
        .unwrap();
        let mut s = Settings::load(&d);
        assert_eq!(
            s.profiles[0].targets,
            vec![SaveTarget::folder("/post"), SaveTarget::Paperless]
        );
        assert_eq!(s.profiles[1].targets, vec![SaveTarget::folder("/bilder")]);
        // two folders: the first is the main one, and what an older version reads
        s.profiles[0].set_targets(vec![
            SaveTarget::folder("/nas/post"),
            SaveTarget::folder("/lokal/post"),
            SaveTarget::Paperless,
        ]);
        s.select("p1");
        assert_eq!(s.folder, PathBuf::from("/nas/post"));
        s.save(&d).unwrap();
        let v: Value =
            serde_json::from_str(&std::fs::read_to_string(d.join("settings.json")).unwrap())
                .unwrap();
        assert_eq!(v["folder"], "/nas/post");
        assert_eq!(v["profiles"][0]["folder"], "/nas/post");
        assert_eq!(v["profiles"][0]["destination"], "both");
        assert_eq!(v["profiles"][0]["targets"][1]["path"], "/lokal/post");
        assert_eq!(Settings::load(&d), s, "a round trip changes nothing");
        // an older version changed the folder (in the profile and the scan values): it becomes
        // the main folder, the second folder and Paperless-ngx stay
        let mut older = v.clone();
        older["folder"] = "/neu".into();
        older["profiles"][0]["folder"] = "/neu".into();
        std::fs::write(d.join("settings.json"), older.to_string()).unwrap();
        let back = Settings::load(&d);
        let p = back.active().unwrap();
        assert_eq!(
            p.targets,
            vec![
                SaveTarget::folder("/neu"),
                SaveTarget::folder("/lokal/post"),
                SaveTarget::Paperless
            ]
        );
        assert_eq!(p.destination, Destination::Both);
        // the folder changed beside the document: the main folder, the others stay
        let mut s = back.clone();
        s.folder = PathBuf::from("/woanders");
        s.sync_active();
        assert_eq!(
            s.active().unwrap().target_folders(),
            [Path::new("/woanders"), Path::new("/lokal/post")]
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn extra_folders_and_the_choice_made_last_are_kept() {
        use crate::profiles::SaveTarget;
        let d = dir("favorites");
        let mut s = Settings::default();
        s.ensure_profiles(NAMES);
        s.favorite_folders = vec![PathBuf::from("/archiv"), PathBuf::from("/steuer")];
        s.profiles[0].ask_targets = true;
        s.profiles[0].last_targets = vec![SaveTarget::folder("/steuer"), SaveTarget::Paperless];
        s.save(&d).unwrap();
        let back = Settings::load(&d);
        assert_eq!(back, s);
        assert!(back.profiles[0].ask_targets && !back.profiles[1].ask_targets);
        // a version without them: nothing asked, no extra folders
        assert!(Settings::default().favorite_folders.is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_automatic_profile_keeps_its_scan_values() {
        let mut s = Settings::default();
        s.ensure_profiles(NAMES);
        s.ensure_automatic("Automatisch");
        let auto = s.profiles.last().unwrap().id.clone();
        assert!(s.select(&auto));
        assert_eq!((s.dpi, s.color, s.duplex, s.crop), (300, true, true, true));
        // the switches beside the document change only what the automatic profile does not fix
        s.dpi = 600;
        s.duplex = false;
        s.crop = false;
        s.ocr = false;
        s.sync_active();
        assert_eq!((s.dpi, s.duplex, s.crop), (300, true, true));
        let p = s.active().unwrap();
        assert_eq!((p.dpi, p.duplex, p.crop, p.ocr), (300, true, true, false));
    }
}
