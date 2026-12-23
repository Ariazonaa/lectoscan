//! Offers the scanner on the local network as an eSCL (AirScan) scanner: iPhone and iPad (Files,
//! Preview), macOS Image Capture, SANE's `airscan` backend on Linux and newer Windows find it by
//! multicast DNS and scan through Lectoscan, with its page preparation (cut, turned upright,
//! cleaned; a text layer in PDFs).
//!
//! eSCL has no authentication: anyone on the local network can scan (with paper in the feeder)
//! and fetch the scan. Nothing else is reachable: no saved files, no settings. Connections from
//! outside the local network are refused unless [`Config::any_source`] allows them.
//!
//! One host at a time: a job is refused (HTTP 503) while any scan runs or the scanner is not
//! reachable for Lectoscan (held by another program or computer); a job's scan makes the button
//! wait until it is over.

pub mod jobs;
pub mod mdns;
pub mod server;
pub mod xml;

use std::io::ErrorKind;
use std::net::IpAddr;
use std::path::Path;
use std::sync::Arc;

use lectoscan_app::core::Core;
use serde::{Deserialize, Serialize};
use tokio::sync::watch;
use tokio::task::JoinHandle;

use crate::jobs::Jobs;
use crate::mdns::{Announcement, Announcer};
use crate::server::Site;

/// The port tried first; when it is taken a free one is used (clients learn it by multicast DNS).
pub const DEFAULT_PORT: u16 = 8080;
/// The name clients show while the scanner's model is not known.
pub const DEFAULT_NAME: &str = "ScanSnap (Lectoscan)";
/// Longest name: one DNS label.
const MAX_NAME: usize = 63;
/// The file in the configuration folder that keeps the installation's UUID.
pub const STATE_FILE: &str = "escl.json";

/// How the server runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    /// Listen and announce only on this address; `None`: every address.
    pub bind: Option<IpAddr>,
    /// `None`: [`DEFAULT_PORT`], or a free port when it is taken. A port given here must be free.
    pub port: Option<u16>,
    /// The name clients show (cut to 63 bytes).
    pub name: String,
    /// Let connections from outside the local network in (not by default).
    pub any_source: bool,
    /// Announce by multicast DNS (off in tests).
    pub announce: bool,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            bind: None,
            port: None,
            name: DEFAULT_NAME.to_owned(),
            any_source: false,
            announce: true,
        }
    }
}

#[derive(Serialize, Deserialize)]
struct State {
    uuid: String,
}

/// The installation's UUID, kept in [`STATE_FILE`] in `dir` (made on first use). Clients tell
/// scanners apart by it; a new one would make them see a new scanner.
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

/// `name` cut to one DNS label (63 bytes) at a character boundary; empty gives the default.
fn label(name: &str) -> String {
    let name = name.trim();
    if name.is_empty() {
        return DEFAULT_NAME.to_owned();
    }
    let mut end = name.len().min(MAX_NAME);
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    name[..end].to_owned()
}

/// Why the server does not start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StartError {
    /// The port asked for is in use by another program, or reserved by the system.
    PortTaken(u16),
    /// Anything else, in plain English.
    Other(String),
}

impl std::fmt::Display for StartError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StartError::PortTaken(p) => write!(f, "eSCL: port {p} is taken or reserved"),
            StartError::Other(e) => f.write_str(e),
        }
    }
}

impl std::error::Error for StartError {}

/// A running eSCL server.
pub struct Running {
    /// The port it listens on.
    pub port: u16,
    /// Whether multicast DNS announces it.
    pub announced: bool,
    jobs: Arc<Jobs>,
    stop: watch::Sender<bool>,
    task: JoinHandle<()>,
    announcer: Option<Announcer>,
}

impl Running {
    /// Whether an eSCL job scans right now.
    pub fn busy(&self) -> bool {
        self.jobs.busy()
    }

    /// Whether a job scans, or waits for its client to fetch it.
    pub fn open(&self) -> bool {
        self.jobs.open()
    }

    /// Turns true when a job's scan starts and false when it is over.
    pub fn scans(&self) -> watch::Receiver<bool> {
        self.jobs.scans()
    }

    /// Takes the announcement back and stops serving. A job's running scan still finishes in the
    /// core; its pages are forgotten, as are those nobody fetched.
    pub async fn stop(self) {
        if let Some(a) = self.announcer {
            let _ = tokio::task::spawn_blocking(move || a.stop()).await;
        }
        let _ = self.stop.send(true);
        let _ = self.task.await;
        self.jobs.close();
    }
}

/// Starts the server for `core` with the UUID kept in `dir`. A failing announcement is only
/// logged: clients can still be given the address by hand.
pub async fn start(core: Arc<Core>, dir: &Path, cfg: &Config) -> Result<Running, StartError> {
    let uuid = installation_uuid(dir).map_err(StartError::Other)?;
    let name = label(&cfg.name);
    let listener = match cfg.port {
        Some(p) => server::listen(cfg.bind, p),
        None => server::listen(cfg.bind, DEFAULT_PORT).or_else(|_| server::listen(cfg.bind, 0)),
    }
    .map_err(|e| match (cfg.port, e.kind()) {
        // Windows says "permission denied" for a port it reserved or another program holds alone
        (Some(p), ErrorKind::AddrInUse | ErrorKind::PermissionDenied) => StartError::PortTaken(p),
        _ => StartError::Other(format!("eSCL: cannot listen: {e}")),
    })?;
    let port = listener
        .local_addr()
        .map_err(|e| StartError::Other(format!("eSCL: {e}")))?
        .port();
    let jobs = Jobs::new(core.clone());
    let announcement = Announcement {
        name: name.clone(),
        uuid: uuid.clone(),
        port,
        duplex: jobs.duplex(),
    };
    let site = Arc::new(Site {
        jobs: jobs.clone(),
        name: name.clone(),
        uuid,
        long_poll: server::LONG_POLL,
    });
    let (stop, rx) = watch::channel(false);
    let task = tokio::spawn(server::serve(listener, site, cfg.any_source, rx));
    let announcer = if cfg.announce {
        let bind = cfg.bind;
        let a = announcement.clone();
        match tokio::task::spawn_blocking(move || Announcer::start(&a, bind)).await {
            Ok(Ok(a)) => Some(a),
            Ok(Err(e)) => {
                core.log()
                    .warn(format!("eSCL: not announced on the network: {e}"));
                None
            }
            Err(e) => {
                core.log()
                    .warn(format!("eSCL: not announced on the network: {e}"));
                None
            }
        }
    } else {
        None
    };
    Ok(Running {
        port,
        announced: announcer.is_some(),
        jobs,
        stop,
        task,
        announcer,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_fit_a_dns_label() {
        assert_eq!(label("  "), DEFAULT_NAME);
        assert_eq!(label("Büro"), "Büro");
        let long = "ä".repeat(40);
        let cut = label(&long);
        assert!(cut.len() <= 63);
        assert_eq!(cut, "ä".repeat(31));
    }

    #[test]
    fn the_uuid_stays() {
        let dir = std::env::temp_dir().join(format!("lectoscan-escl-uuid-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let a = installation_uuid(&dir).unwrap();
        let b = installation_uuid(&dir).unwrap();
        assert_eq!(a, b);
        assert!(uuid::Uuid::parse_str(&a).is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
