//! Scripts and Home Assistant: Lectoscan tells what the scanner does and scans on request.
//!
//! - [`api`]: a local HTTP API (`/api/v1/...`) with a bearer token: status, profiles, scanning
//!   with a profile, the recently saved documents and a stream of events (server-sent events).
//!   It listens on 127.0.0.1 unless told otherwise and refuses every request a web page makes.
//! - [`mqtt`]: publishes the state to an MQTT broker with Home Assistant discovery (sensors, an
//!   event entity and a button per profile) and scans when such a button is pressed.
//! - [`hub`]: what both share with the host (the service or the desktop app): the events, the
//!   status, and scanning with a profile and saving right away.
//!
//! Nothing here ever hands out the text of a document or a file's content: names, page counts,
//! times and the profile only.

pub mod api;
pub mod hub;
pub mod mqtt;
pub mod push;

use std::path::Path;

use serde::{Deserialize, Serialize};

pub use hub::{Event, Hub, Job, Keep, Outcome, Refused, Source, Status};
pub use lectoscan_app::settings::DEFAULT_API_PORT;

/// The file in the configuration folder that keeps the installation's UUID. The eSCL server
/// (crate `lectoscan-escl`) keeps it in the same file, so phones and Home Assistant see the same
/// installation.
pub const STATE_FILE: &str = "escl.json";

#[derive(Serialize, Deserialize)]
struct State {
    uuid: String,
}

/// The installation's UUID, kept in [`STATE_FILE`] in `dir` (made on first use).
pub fn installation_uuid(dir: &Path) -> Result<String, String> {
    let file = dir.join(STATE_FILE);
    if let Ok(text) = std::fs::read_to_string(&file)
        && let Ok(s) = serde_json::from_str::<State>(&text)
        && uuid::Uuid::parse_str(&s.uuid).is_ok()
    {
        return Ok(s.uuid);
    }
    let uuid = uuid::Uuid::new_v4().to_string();
    let text =
        serde_json::to_string_pretty(&State { uuid: uuid.clone() }).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(dir)
        .and_then(|()| std::fs::write(&file, text))
        .map_err(|e| format!("cannot write {}: {e}", file.display()))?;
    Ok(uuid)
}

/// The short id in topic names: the first eight hex digits of the installation's UUID, as in
/// the eSCL server's host name (`lectoscan-4f1c2d3e`). No serial number, no address.
pub fn short_id(uuid: &str) -> String {
    uuid.chars()
        .filter(char::is_ascii_hexdigit)
        .take(8)
        .collect::<String>()
        .to_ascii_lowercase()
}

/// A new API token: 32 random bytes from the system, as 64 hex digits.
pub fn new_token() -> Result<String, String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| format!("no random numbers: {e}"))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// Whether a token is usable: at least 16 characters, visible ASCII only.
pub fn token_ok(token: &str) -> bool {
    token.len() >= 16 && token.chars().all(|c| c.is_ascii_graphic())
}

/// Compares two tokens in constant time (for equal lengths): every byte is looked at, so the
/// answer's timing tells nothing about how much of a guess was right.
pub fn same_token(given: &[u8], expected: &[u8]) -> bool {
    if given.len() != expected.len() {
        return false;
    }
    let diff = given
        .iter()
        .zip(expected)
        .fold(0u8, |acc, (a, b)| acc | (a ^ b));
    std::hint::black_box(diff) == 0
}

/// `secs` since 1970 (UTC) as ISO 8601, as Home Assistant's timestamp sensors read it.
pub fn iso_time(secs: i64) -> String {
    time::OffsetDateTime::from_unix_timestamp(secs)
        .ok()
        .and_then(|t| {
            t.format(&time::format_description::well_known::Rfc3339)
                .ok()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_uuid_stays_and_gives_a_short_id() {
        let dir =
            std::env::temp_dir().join(format!("lectoscan-automation-uuid-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let a = installation_uuid(&dir).unwrap();
        assert_eq!(a, installation_uuid(&dir).unwrap());
        assert_eq!(short_id(&a).len(), 8);
        assert_eq!(short_id("4F1C2D3E-0000-4000-8000-00000000ABCD"), "4f1c2d3e");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn tokens_are_long_random_and_compared_fully() {
        let a = new_token().unwrap();
        let b = new_token().unwrap();
        assert_eq!(a.len(), 64);
        assert_ne!(a, b);
        assert!(token_ok(&a));
        assert!(!token_ok("short"));
        assert!(!token_ok("with a space in it, long enough"));
        assert!(same_token(a.as_bytes(), a.as_bytes()));
        assert!(!same_token(a.as_bytes(), b.as_bytes()));
        assert!(!same_token(&a.as_bytes()[..63], a.as_bytes()));
        assert!(!same_token(b"", a.as_bytes()));
    }

    #[test]
    fn times_are_iso_8601() {
        assert_eq!(iso_time(0), "1970-01-01T00:00:00Z");
        assert_eq!(iso_time(1_797_000_000), "2026-12-11T14:40:00Z");
    }
}
