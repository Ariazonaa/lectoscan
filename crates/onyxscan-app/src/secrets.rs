//! PDF passwords of the profiles, kept in the system's credential store (Windows Credential
//! Manager, the Secret Service on Linux), never in `settings.json` or a backup.
//!
//! One entry per profile, named after the profile's id. Only profiles that save PDFs with a
//! password have one: switching a profile back to PDF/A or deleting it removes its entry.

use std::collections::HashMap;
use std::sync::Mutex;

/// Where the passwords are kept. Errors are plain English (the store's own words); the core
/// puts them into the user's language.
pub trait SecretStore: Send + Sync {
    /// The password of the profile `id`; `Ok(None)` when none is stored.
    fn get(&self, id: &str) -> Result<Option<String>, String>;
    /// Stores `password` for the profile `id`, replacing an older one.
    fn set(&self, id: &str, password: &str) -> Result<(), String>;
    /// Removes the password of the profile `id`; no error when there is none.
    fn delete(&self, id: &str) -> Result<(), String>;
}

/// The service name the entries are filed under.
const SERVICE: &str = "Onyxscan";

/// The entry's user name for the profile `id`.
fn account(id: &str) -> String {
    format!("pdf-password:{id}")
}

/// The system's credential store (crate `keyring`).
pub struct SystemStore;

impl SystemStore {
    fn entry(id: &str) -> Result<keyring::Entry, String> {
        keyring::Entry::new(SERVICE, &account(id)).map_err(|e| e.to_string())
    }
}

impl SecretStore for SystemStore {
    fn get(&self, id: &str) -> Result<Option<String>, String> {
        match Self::entry(id)?.get_password() {
            Ok(p) => Ok(Some(p)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    }

    fn set(&self, id: &str, password: &str) -> Result<(), String> {
        Self::entry(id)?
            .set_password(password)
            .map_err(|e| e.to_string())
    }

    fn delete(&self, id: &str) -> Result<(), String> {
        match Self::entry(id)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(e.to_string()),
        }
    }
}

/// Passwords in memory only, for tests and the test build (never touches the system's store).
#[derive(Default)]
pub struct MemoryStore {
    entries: Mutex<HashMap<String, String>>,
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

    fn check(&self) -> Result<std::sync::MutexGuard<'_, HashMap<String, String>>, String> {
        match &self.broken {
            Some(m) => Err(m.clone()),
            None => Ok(self.entries.lock().unwrap_or_else(|p| p.into_inner())),
        }
    }

    /// The ids that have a password (tests).
    pub fn ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = self
            .entries
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .keys()
            .cloned()
            .collect();
        ids.sort();
        ids
    }
}

impl SecretStore for MemoryStore {
    fn get(&self, id: &str) -> Result<Option<String>, String> {
        Ok(self.check()?.get(id).cloned())
    }

    fn set(&self, id: &str, password: &str) -> Result<(), String> {
        self.check()?.insert(id.to_owned(), password.to_owned());
        Ok(())
    }

    fn delete(&self, id: &str) -> Result<(), String> {
        self.check()?.remove(id);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_memory_store_keeps_replaces_and_forgets() {
        let s = MemoryStore::default();
        assert_eq!(s.get("p1"), Ok(None));
        s.set("p1", "eins").unwrap();
        s.set("p1", "zwei").unwrap();
        s.set("p2", "drei").unwrap();
        assert_eq!(s.get("p1"), Ok(Some("zwei".into())));
        s.delete("p1").unwrap();
        s.delete("p1").unwrap();
        assert_eq!(s.ids(), ["p2"]);
        let b = MemoryStore::broken("no secret service");
        assert_eq!(b.get("p2"), Err("no secret service".into()));
        assert!(b.set("p2", "x").is_err());
    }

    #[test]
    fn entries_are_named_after_the_profile_id() {
        assert_eq!(account("p18f3a"), "pdf-password:p18f3a");
    }
}
