//! What this computer keeps per iX2500, like SSH's known_hosts: the pinned key, the certificate's
//! hash and the key approved on the touch panel (snapctl `docs/protocol.md` sections 3.1 and
//! 6.7). One JSON file, keyed by the scanner's serial number, written whole and replaced in one
//! step. The approved key is a secret: the file stays in the app folder and is never logged.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::Error;

/// One scanner as this computer knows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Known {
    /// SHA-256 of the scanner's SubjectPublicKeyInfo, lower-case hex: the pin.
    pub spki_sha256: String,
    /// SHA-256 of the whole certificate, lower-case hex (shown, not checked).
    pub cert_sha256: String,
    /// The key the panel approved for this computer; `None` until approved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct File {
    version: u32,
    #[serde(default)]
    scanners: BTreeMap<String, Known>,
}

/// The file of known iX2500 scanners (`ix2500.json` in the app folder), or none: then no iX2500
/// can be used (only paired), as the command-line tool without a state folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trust {
    path: Option<PathBuf>,
}

impl Trust {
    /// The known scanners in `path`.
    pub fn file(path: impl Into<PathBuf>) -> Trust {
        Trust {
            path: Some(path.into()),
        }
    }

    /// No file: nothing known, nothing stored.
    pub fn none() -> Trust {
        Trust { path: None }
    }

    /// Where the file lives, if any.
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    fn read(&self) -> Result<File, Error> {
        let Some(path) = &self.path else {
            return Ok(File::default());
        };
        match std::fs::read_to_string(path) {
            Ok(text) => serde_json::from_str(&text)
                .map_err(|e| Error::Identity(format!("{} invalid: {e}", path.display()))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(File::default()),
            Err(e) => Err(Error::Identity(format!(
                "{} cannot be read: {e}",
                path.display()
            ))),
        }
    }

    fn write(&self, file: &File) -> Result<(), Error> {
        let Some(path) = &self.path else {
            return Err(Error::Identity(
                "no folder to keep the scanner's key in".into(),
            ));
        };
        let failed = |e: std::io::Error| {
            Error::Identity(format!("{} cannot be written: {e}", path.display()))
        };
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir).map_err(failed)?;
        }
        let text = serde_json::to_string_pretty(file)
            .map_err(|e| Error::Identity(format!("{} not written: {e}", path.display())))?;
        let tmp = path.with_extension("json.new");
        std::fs::write(&tmp, format!("{text}\n")).map_err(failed)?;
        std::fs::rename(&tmp, path).map_err(failed)
    }

    /// What is known about the scanner with this serial number.
    pub fn get(&self, serial: &str) -> Result<Option<Known>, Error> {
        Ok(self.read()?.scanners.get(serial).cloned())
    }

    /// Stores what is known about a scanner, replacing what was there.
    pub fn put(&self, serial: &str, known: Known) -> Result<(), Error> {
        let mut file = self.read()?;
        file.version = 1;
        file.scanners.insert(serial.to_owned(), known);
        self.write(&file)
    }

    /// Forgets a scanner's key and approval on purpose (the user's choice after the scanner was
    /// reset or replaced); `true` if it was known.
    pub fn forget(&self, serial: &str) -> Result<bool, Error> {
        let mut file = self.read()?;
        let was = file.scanners.remove(serial).is_some();
        if was {
            file.version = 1;
            self.write(&file)?;
        }
        Ok(was)
    }

    /// Forgets every scanner; `true` if any was known.
    pub fn forget_all(&self) -> Result<bool, Error> {
        let mut file = self.read()?;
        let was = !file.scanners.is_empty();
        if was {
            file.scanners.clear();
            file.version = 1;
            self.write(&file)?;
        }
        Ok(was)
    }

    /// The serial numbers known.
    pub fn serials(&self) -> Result<Vec<String>, Error> {
        Ok(self.read()?.scanners.into_keys().collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("lectoscan-trust-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    fn known(key: Option<&str>) -> Known {
        Known {
            spki_sha256: "aa".repeat(32),
            cert_sha256: "bb".repeat(32),
            key: key.map(str::to_owned),
        }
    }

    #[test]
    fn stores_reads_and_forgets() {
        let d = dir("store");
        let t = Trust::file(d.join("ix2500.json"));
        assert_eq!(t.get("TEST000002").unwrap(), None);
        t.put("TEST000002", known(Some("K"))).unwrap();
        assert_eq!(t.get("TEST000002").unwrap(), Some(known(Some("K"))));
        assert_eq!(t.serials().unwrap(), ["TEST000002"]);
        t.put("TEST000003", known(None)).unwrap();
        let text = std::fs::read_to_string(d.join("ix2500.json")).unwrap();
        assert!(text.contains("\"version\": 1"), "{text}");
        assert!(!text.contains("\"key\": null"), "{text}");
        assert!(t.forget("TEST000002").unwrap());
        assert!(!t.forget("TEST000002").unwrap());
        assert!(t.forget_all().unwrap());
        assert_eq!(t.serials().unwrap(), Vec::<String>::new());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn without_a_file_nothing_is_known_or_stored() {
        let t = Trust::none();
        assert_eq!(t.get("X").unwrap(), None);
        assert!(t.put("X", known(None)).is_err());
    }

    #[test]
    fn a_damaged_file_is_an_error_not_an_empty_list() {
        let d = dir("damaged");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("ix2500.json"), "{ not json").unwrap();
        let t = Trust::file(d.join("ix2500.json"));
        assert!(matches!(t.get("X"), Err(Error::Identity(_))));
        let _ = std::fs::remove_dir_all(&d);
    }
}
