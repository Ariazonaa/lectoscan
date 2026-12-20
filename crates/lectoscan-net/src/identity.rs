//! Host identity used to register with the scanner: borrowed (Phase 0) or our own (`pair`).

use std::path::Path;

use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::io::Write;

use serde::Deserialize;
use serde_json::Value;

use crate::Error;

/// Host identity used to register with the scanner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identity {
    /// 8-byte host id.
    pub host_id: [u8; 8],
    /// Host MAC address.
    pub host_mac: [u8; 6],
    /// Host port announced to the scanner.
    pub host_port: u16,
    /// User id (`current_user_id` of the 0x0410 call).
    pub user_id: String,
    /// Profile id (`prof_id` of the 0x0610 call).
    pub prof_id: String,
}

#[derive(Deserialize)]
struct Raw {
    host_id: String,
    host_mac: String,
    host_port: u16,
    json_calls: Vec<Call>,
}

#[derive(Deserialize)]
struct Call {
    sub: String,
    request: Value,
}

fn hex<const N: usize>(name: &str, s: &str) -> Result<[u8; N], Error> {
    let bad = || Error::Identity(format!("{name}: {} hex digits expected", 2 * N));
    if s.len() != 2 * N || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(bad());
    }
    let mut out = [0u8; N];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).map_err(|_| bad())?;
    }
    Ok(out)
}

fn find(calls: &[Call], sub: u16, field: &str) -> Result<String, Error> {
    calls
        .iter()
        .find(|c| {
            c.sub
                .strip_prefix("0x")
                .and_then(|h| u16::from_str_radix(h, 16).ok())
                == Some(sub)
        })
        .and_then(|c| c.request.get(field))
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| Error::Identity(format!("{field} missing in call 0x{sub:04x}")))
}

/// Host port announced to the scanner (the one ScanSnap Home uses).
pub const HOST_PORT: u16 = 55265;

/// 8 random bytes from the standard library's per-instance random hash keys.
fn random_u64() -> u64 {
    let mut h = RandomState::new().build_hasher();
    h.write_u128(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos()),
    );
    h.finish()
}

fn hex_string(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn random_hex32() -> String {
    hex_string(&[random_u64().to_be_bytes(), random_u64().to_be_bytes()].concat())
}

impl Identity {
    /// A new identity for pairing: random host ID, user ID and profile ID.
    pub fn generate(host_mac: [u8; 6]) -> Identity {
        Identity {
            host_id: random_u64().to_be_bytes(),
            host_mac,
            host_port: HOST_PORT,
            user_id: random_hex32(),
            prof_id: random_hex32(),
        }
    }

    /// Writes the identity in the format [`Identity::load`] reads. Never overwrites a file.
    pub fn save_new(&self, path: impl AsRef<Path>) -> Result<(), Error> {
        let path = path.as_ref();
        let json = serde_json::json!({
            "host_id": hex_string(&self.host_id),
            "host_mac": hex_string(&self.host_mac),
            "host_port": self.host_port,
            "json_calls": [
                {"sub": "0x0410", "request": {"current_user_id": self.user_id}},
                {"sub": "0x0610", "request": {"prof_id": self.prof_id}},
            ],
        });
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .map_err(|e| Error::Identity(format!("{} cannot be created: {e}", path.display())))?;
        f.write_all(
            format!(
                "{json:#}
"
            )
            .as_bytes(),
        )
        .map_err(|e| Error::Identity(format!("{} cannot be written: {e}", path.display())))
    }

    /// Host ID as 16 lowercase hex characters, as the scanner lists it.
    pub fn host_id_hex(&self) -> String {
        hex_string(&self.host_id)
    }

    /// Loads the identity from a JSON file.
    pub fn load(path: impl AsRef<Path>) -> Result<Identity, Error> {
        let path = path.as_ref();
        let text = std::fs::read_to_string(path)
            .map_err(|e| Error::Identity(format!("{} cannot be read: {e}", path.display())))?;
        let raw: Raw = serde_json::from_str(&text)
            .map_err(|e| Error::Identity(format!("{} invalid: {e}", path.display())))?;
        Identity::from_raw(raw)
    }

    /// Reads the identity from JSON already parsed (the format of [`Identity::load`]), e.g. the
    /// `identity` part of an app backup.
    pub fn from_value(v: &Value) -> Result<Identity, Error> {
        let raw =
            Raw::deserialize(v).map_err(|e| Error::Identity(format!("identity invalid: {e}")))?;
        Identity::from_raw(raw)
    }

    fn from_raw(raw: Raw) -> Result<Identity, Error> {
        Ok(Identity {
            host_id: hex("host_id", &raw.host_id)?,
            host_mac: hex("host_mac", &raw.host_mac)?,
            host_port: raw.host_port,
            user_id: find(&raw.json_calls, 0x0410, "current_user_id")?,
            prof_id: find(&raw.json_calls, 0x0610, "prof_id")?,
        })
    }
}
