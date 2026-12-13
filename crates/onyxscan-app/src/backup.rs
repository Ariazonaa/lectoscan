//! The backup file for moving to a new PC: identity, settings and the scanner address in one
//! versioned JSON file.
//!
//! ```json
//! {
//!   "format": "onyxscan-sicherung",
//!   "version": 1,
//!   "created": "2026-12-13T10:00",
//!   "app_version": "0.1.0",
//!   "identity": { ...identity.json as it is... } | null,
//!   "settings": { ...settings.json... } | null,
//!   "scanner": { "ip": "..." } | null
//! }
//! ```
//!
//! A plain `identity.json` (the older "Kennung sichern") is read as a backup with only an identity.

use std::net::Ipv4Addr;

use onyxscan_net::Identity;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::settings::Settings;

/// Value of the `format` field.
pub const FORMAT: &str = "onyxscan-sicherung";
/// Newest format version this app writes and reads.
pub const VERSION: u32 = 1;

/// The file as written.
#[derive(Debug, Serialize)]
pub(crate) struct BackupFile {
    pub format: &'static str,
    pub version: u32,
    pub created: String,
    pub app_version: &'static str,
    pub identity: Option<Value>,
    pub settings: Option<Settings>,
    pub scanner: Option<ScannerEntry>,
}

/// The remembered scanner address.
#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct ScannerEntry {
    pub ip: Ipv4Addr,
}

/// What a backup file holds, checked.
#[derive(Debug)]
pub(crate) struct Contents {
    /// `sicherung` or `kennung` (a plain identity file).
    pub kind: &'static str,
    pub identity: Option<Identity>,
    pub settings: Option<Settings>,
    pub scanner: Option<Ipv4Addr>,
}

/// What happens to the identity on import.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum IdentityPlan {
    /// This PC has none: the backup's identity is taken.
    Take,
    /// This PC already has the very same identity.
    Same,
    /// This PC has another identity; it stays (replacing it would orphan its pairing).
    Kept,
    /// The file holds no identity.
    None,
}

/// What the window shows before importing.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BackupInfo {
    /// `sicherung` or `kennung` (a plain identity file).
    pub kind: &'static str,
    /// What would happen to the identity.
    pub identity: IdentityPlan,
    /// The settings in the file.
    pub settings: Option<Settings>,
    /// They differ from the current ones (importing them needs a confirmation).
    pub settings_differ: bool,
    /// The default folder of the file's settings does not exist on this PC.
    pub folder_missing: bool,
    /// The file holds a scanner address.
    pub scanner: bool,
}

/// What an import did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ImportOutcome {
    /// What happened to the identity.
    pub identity: IdentityPlan,
    /// The settings were replaced.
    pub settings_replaced: bool,
    /// The scanner address was taken over.
    pub scanner_set: bool,
}

/// Reads a backup or a plain identity file.
pub(crate) fn parse(text: &str) -> Result<Contents, String> {
    const NOT_OURS: &str = "Keine Onyxscan-Sicherung";
    let v: Value = serde_json::from_str(text).map_err(|_| NOT_OURS.to_owned())?;
    if v.get("host_id").is_some() && v.get("format").is_none() {
        let id = Identity::from_value(&v).map_err(|e| e.to_string())?;
        return Ok(Contents {
            kind: "kennung",
            identity: Some(id),
            settings: None,
            scanner: None,
        });
    }
    if v.get("format").and_then(Value::as_str) != Some(FORMAT) {
        return Err(NOT_OURS.into());
    }
    let version = v.get("version").and_then(Value::as_u64).unwrap_or(0);
    if version == 0 {
        return Err("Sicherung ohne gültige Version".into());
    }
    if version > u64::from(VERSION) {
        return Err("Sicherung stammt aus einer neueren Onyxscan-Version".into());
    }
    let present = |key: &str| v.get(key).filter(|x| !x.is_null());
    let identity = present("identity")
        .map(Identity::from_value)
        .transpose()
        .map_err(|e| e.to_string())?;
    let settings = present("settings")
        .map(Settings::deserialize)
        .transpose()
        .map_err(|e| format!("Einstellungen in der Sicherung ungültig: {e}"))?;
    let scanner = present("scanner")
        .map(|s| ScannerEntry::deserialize(s).map(|e| e.ip))
        .transpose()
        .map_err(|e| format!("Scanner-Adresse in der Sicherung ungültig: {e}"))?;
    Ok(Contents {
        kind: "sicherung",
        identity,
        settings,
        scanner,
    })
}
