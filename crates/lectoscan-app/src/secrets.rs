//! Secrets of the profiles (PDF passwords, Paperless-ngx API tokens, WebDAV passwords, S3 keys), of the automation (the
//! local API's token, the MQTT password) and of the scanner (the Wi-Fi password of an iX500,
//! iX100 or iX110), kept in the system's credential store (Windows
//! Credential Manager, the Secret Service on Linux), never in `settings.json`, a backup, the log
//! or the diagnostics.
//!
//! One entry per profile and kind, named after the profile's id. Only profiles that use a secret
//! have one: switching a profile back to PDF/A (or to saving into the folder only) or deleting it
//! removes its entry.

use std::collections::HashMap;
use std::sync::Mutex;

/// What a stored secret is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    /// The password a profile's PDFs are encrypted with.
    PdfPassword,
    /// The API token a profile sends its PDFs to Paperless-ngx with.
    PaperlessToken,
    /// The password a profile uploads its files to a WebDAV server with.
    WebdavPassword,
    /// The secret key a profile uploads its files to S3 storage with.
    S3Secret,
    /// The token scripts use for Lectoscan's local API (one, under [`AUTOMATION`]).
    ApiToken,
    /// The password for the MQTT broker (one, under [`AUTOMATION`]).
    MqttPassword,
    /// The secret of the service that sends notifications (one, under [`AUTOMATION`], see
    /// [`crate::push`]).
    PushToken,
    /// The Wi-Fi password the user entered for an iX500, iX100 or iX110 (one, under
    /// [`SCANNER`]); without one the factory password is used.
    ScannerPassword,
    /// The password of a shared folder the scanner saves to by itself (one per folder, see
    /// [`crate::scanner_folders`]).
    ScannerFolder,
}

/// The id the automation's secrets ([`Kind::ApiToken`], [`Kind::MqttPassword`]) are kept under.
pub const AUTOMATION: &str = "automation";

/// The id the scanner's password ([`Kind::ScannerPassword`]) is kept under.
pub const SCANNER: &str = "scanner";

/// Where the secrets are kept. Errors are plain English (the store's own words); the core puts
/// them into the user's language.
pub trait SecretStore: Send + Sync {
    /// The secret of `kind` of the profile `id`; `Ok(None)` when none is stored.
    fn get(&self, kind: Kind, id: &str) -> Result<Option<String>, String>;
    /// Stores `secret` of `kind` for the profile `id`, replacing an older one.
    fn set(&self, kind: Kind, id: &str, secret: &str) -> Result<(), String>;
    /// Removes the secret of `kind` of the profile `id`; no error when there is none.
    fn delete(&self, kind: Kind, id: &str) -> Result<(), String>;
}

/// The service name the entries are filed under.
const SERVICE: &str = "Lectoscan";
/// The service name of the app's old name (see [`crate::legacy`]).
const OLD_SERVICE: &str = "Onyxscan";

/// The entry's user name for the secret of `kind` of the profile `id`.
fn account(kind: Kind, id: &str) -> String {
    match kind {
        Kind::PdfPassword => format!("pdf-password:{id}"),
        Kind::PaperlessToken => format!("paperless-token:{id}"),
        Kind::WebdavPassword => format!("webdav-password:{id}"),
        Kind::S3Secret => format!("s3-secret:{id}"),
        Kind::ApiToken => format!("api-token:{id}"),
        Kind::MqttPassword => format!("mqtt-password:{id}"),
        Kind::PushToken => format!("push-token:{id}"),
        Kind::ScannerPassword => format!("scanner-password:{id}"),
        Kind::ScannerFolder => format!("scanner-folder:{id}"),
    }
}

/// The system's credential store (crate `keyring`).
pub struct SystemStore {
    service: &'static str,
}

impl Default for SystemStore {
    fn default() -> SystemStore {
        SystemStore { service: SERVICE }
    }
}

impl SystemStore {
    /// The entries of the app's old name, Onyxscan: only read, to copy them (see
    /// [`crate::legacy::copy_secrets`]).
    pub fn old_name() -> SystemStore {
        SystemStore {
            service: OLD_SERVICE,
        }
    }

    fn entry(&self, kind: Kind, id: &str) -> Result<keyring::Entry, String> {
        keyring::Entry::new(self.service, &account(kind, id)).map_err(|e| e.to_string())
    }
}

impl SecretStore for SystemStore {
    fn get(&self, kind: Kind, id: &str) -> Result<Option<String>, String> {
        match self.entry(kind, id)?.get_password() {
            Ok(p) => Ok(Some(p)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    }

    fn set(&self, kind: Kind, id: &str, secret: &str) -> Result<(), String> {
        self.entry(kind, id)?
            .set_password(secret)
            .map_err(|e| e.to_string())
    }

    fn delete(&self, kind: Kind, id: &str) -> Result<(), String> {
        match self.entry(kind, id)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(e.to_string()),
        }
    }
}

/// The secrets of a [`MemoryStore`], by kind and profile id.
type Entries = HashMap<(Kind, String), String>;

/// Secrets in memory only, for tests and the test build (never touches the system's store).
#[derive(Default)]
pub struct MemoryStore {
    entries: Mutex<Entries>,
    /// Every call fails with this message (a store that is not reachable).
    broken: Option<String>,
}

impl MemoryStore {
    /// A store whose every call fails with `message`, like a missing Secret Service.
    pub fn broken(message: &str) -> MemoryStore {
        MemoryStore {
            entries: Mutex::default(),
            broken: Some(message.to_owned()),
        }
    }

    fn check(&self) -> Result<std::sync::MutexGuard<'_, Entries>, String> {
        match &self.broken {
            Some(m) => Err(m.clone()),
            None => Ok(self.entries.lock().unwrap_or_else(|p| p.into_inner())),
        }
    }

    /// The ids that have a PDF password (tests).
    pub fn ids(&self) -> Vec<String> {
        self.ids_of(Kind::PdfPassword)
    }

    /// The ids that have a secret of `kind` (tests).
    pub fn ids_of(&self, kind: Kind) -> Vec<String> {
        let mut ids: Vec<String> = self
            .entries
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .keys()
            .filter(|(k, _)| *k == kind)
            .map(|(_, id)| id.clone())
            .collect();
        ids.sort();
        ids
    }
}

impl SecretStore for MemoryStore {
    fn get(&self, kind: Kind, id: &str) -> Result<Option<String>, String> {
        Ok(self.check()?.get(&(kind, id.to_owned())).cloned())
    }

    fn set(&self, kind: Kind, id: &str, secret: &str) -> Result<(), String> {
        self.check()?
            .insert((kind, id.to_owned()), secret.to_owned());
        Ok(())
    }

    fn delete(&self, kind: Kind, id: &str) -> Result<(), String> {
        self.check()?.remove(&(kind, id.to_owned()));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_memory_store_keeps_replaces_and_forgets() {
        use Kind::{PaperlessToken, PdfPassword};
        let s = MemoryStore::default();
        assert_eq!(s.get(PdfPassword, "p1"), Ok(None));
        s.set(PdfPassword, "p1", "eins").unwrap();
        s.set(PdfPassword, "p1", "zwei").unwrap();
        s.set(PdfPassword, "p2", "drei").unwrap();
        s.set(PaperlessToken, "p1", "token").unwrap();
        assert_eq!(s.get(PdfPassword, "p1"), Ok(Some("zwei".into())));
        assert_eq!(s.get(PaperlessToken, "p1"), Ok(Some("token".into())));
        s.delete(PdfPassword, "p1").unwrap();
        s.delete(PdfPassword, "p1").unwrap();
        assert_eq!(s.ids(), ["p2"]);
        assert_eq!(s.ids_of(PaperlessToken), ["p1"], "the kinds are kept apart");
        let b = MemoryStore::broken("no secret service");
        assert_eq!(b.get(PdfPassword, "p2"), Err("no secret service".into()));
        assert!(b.set(PaperlessToken, "p2", "x").is_err());
    }

    #[test]
    fn entries_are_named_after_the_kind_and_the_profile_id() {
        // the PDF password's name is the one older versions stored it under
        assert_eq!(account(Kind::PdfPassword, "p18f3a"), "pdf-password:p18f3a");
        assert_eq!(
            account(Kind::PaperlessToken, "p18f3a"),
            "paperless-token:p18f3a"
        );
        assert_eq!(account(Kind::ApiToken, AUTOMATION), "api-token:automation");
        assert_eq!(
            account(Kind::MqttPassword, AUTOMATION),
            "mqtt-password:automation"
        );
        assert_eq!(
            account(Kind::ScannerPassword, SCANNER),
            "scanner-password:scanner"
        );
    }
}
