//! App settings, stored as JSON in the app folder.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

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

/// Everything the user can set.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Default folder for PDFs.
    pub folder: PathBuf,
    /// File name pattern with `{datum}`, `{zeit}`, `{nr}`.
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
        }
    }
}

impl Settings {
    /// Reads `settings.json` from `dir`; missing or broken files give the defaults.
    pub fn load(dir: &Path) -> Settings {
        std::fs::read_to_string(dir.join("settings.json"))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    /// Writes `settings.json` into `dir` (creates it).
    pub fn save(&self, dir: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(dir)?;
        let json = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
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
