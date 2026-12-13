//! App settings, stored as JSON in the app folder.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::i18n::{self, Lang};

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

/// The language of the window and messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    /// As the system: German on a German system, English everywhere else.
    #[default]
    Auto,
    /// German.
    De,
    /// English.
    En,
}

impl Language {
    /// The language to use now (`Auto` asks the system).
    pub fn resolve(self) -> Lang {
        match self {
            Language::Auto => i18n::detect(),
            Language::De => Lang::De,
            Language::En => Lang::En,
        }
    }
}

/// Everything the user can set.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Default folder for PDFs.
    pub folder: PathBuf,
    /// File name pattern with `{datum}` (or `{date}`), `{zeit}` (or `{time}`), `{nr}`.
    pub name_pattern: String,
    /// Behaviour of the panel's Scan button.
    pub after_button: AfterButton,
    /// Start with Windows (in the notification area).
    pub autostart: bool,
    /// Resolution: 150, 300 or 600.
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
    /// Leave blank pages (empty back sides) out of the PDF.
    pub drop_blank: bool,
    /// Look for a new version at start and once a day (installing always waits for a click).
    pub update_check: bool,
    /// Language of the window and messages.
    pub language: Language,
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
            drop_blank: true,
            update_check: true,
            language: Language::Auto,
        }
    }
}

/// The file as a JSON object, if it is one.
fn read_object(dir: &Path) -> Option<Map<String, Value>> {
    let text = std::fs::read_to_string(dir.join("settings.json")).ok()?;
    match serde_json::from_str(&text).ok()? {
        Value::Object(m) => Some(m),
        _ => None,
    }
}

fn as_object(s: &Settings) -> Map<String, Value> {
    match serde_json::to_value(s) {
        Ok(Value::Object(m)) => m,
        _ => Map::new(),
    }
}

/// Whether `value` is a valid `key` for this version: put into `base` it still reads as settings.
fn readable(base: &Map<String, Value>, key: &str, value: &Value) -> bool {
    let mut trial = base.clone();
    trial.insert(key.to_owned(), value.clone());
    serde_json::from_value::<Settings>(Value::Object(trial)).is_ok()
}

impl Settings {
    /// Reads `settings.json` from `dir`, value by value: what this version cannot read (a choice
    /// added by a newer version, a broken value) keeps its default, everything else is kept. A
    /// missing or broken file gives the defaults. An update must never lose the user's settings.
    pub fn load(dir: &Path) -> Settings {
        let Some(file) = read_object(dir) else {
            return Settings::default();
        };
        let mut merged = as_object(&Settings::default());
        for (key, value) in file {
            if merged.contains_key(&key) && readable(&merged, &key, &value) {
                merged.insert(key, value);
            }
        }
        serde_json::from_value(Value::Object(merged)).unwrap_or_default()
    }

    /// Writes `settings.json` into `dir` (creates it). What a newer version stored stays: keys
    /// this version does not know, and values it could not read and the user has not changed.
    pub fn save(&self, dir: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(dir)?;
        let ours = as_object(self);
        let defaults = as_object(&Settings::default());
        let mut out = read_object(dir).unwrap_or_default();
        for (key, value) in &ours {
            let keep_newer = out.get(key).is_some_and(|old| {
                !readable(&defaults, key, old) && defaults.get(key) == Some(value)
            });
            if !keep_newer {
                out.insert(key.clone(), value.clone());
            }
        }
        let json =
            serde_json::to_string_pretty(&Value::Object(out)).map_err(std::io::Error::other)?;
        std::fs::write(dir.join("settings.json"), json)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    }

    fn dir(tag: &str) -> PathBuf {
        let d =
            std::env::temp_dir().join(format!("onyxscan-settings-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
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
            r#"{"language": "fr", "ocr": false}"#,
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
        assert_eq!(v["language"], "fr");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn save_and_load_round_trip() {
        let dir = std::env::temp_dir().join(format!("onyxscan-settings-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let s = Settings {
            dpi: 600,
            after_button: AfterButton::SaveDirectly,
            color: false,
            drop_blank: false,
            ..Settings::default()
        };
        s.save(&dir).unwrap();
        assert_eq!(Settings::load(&dir), s);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_or_broken_file_gives_defaults() {
        let dir =
            std::env::temp_dir().join(format!("onyxscan-settings-bad-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(Settings::load(&dir), Settings::default());
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("settings.json"), "{kaputt").unwrap();
        assert_eq!(Settings::load(&dir), Settings::default());
        // unknown or missing fields keep defaults (older files without `ocr` get it switched on)
        std::fs::write(dir.join("settings.json"), r#"{"dpi":150,"neu":1}"#).unwrap();
        assert_eq!(Settings::load(&dir).dpi, 150);
        assert!(Settings::load(&dir).ocr);
        // files from before grey and blank pages keep colour and drop blank pages
        assert!(Settings::load(&dir).color);
        assert!(Settings::load(&dir).drop_blank);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
