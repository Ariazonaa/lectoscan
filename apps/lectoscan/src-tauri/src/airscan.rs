//! AirScan (eSCL) in the desktop app: other devices on the local network scan through Lectoscan
//! while it runs (crate `lectoscan-escl`, as in the service). It has no password, so it is off
//! until switched on in the settings.
//!
//! A job's pages go to the device that asked for them and nowhere else: not into the windows, not
//! into a folder, not into the list of recently saved documents. The windows only show that a
//! scan runs.

use std::path::Path;
use std::sync::Arc;

use lectoscan_app::core::{AppDirs, Core};
use lectoscan_app::i18n::{t, tf};
use lectoscan_app::settings::AirScan;
use lectoscan_escl::{Config, Running, StartError};
use serde::Serialize;
use tauri::{AppHandle, Manager, State};
use tokio::sync::{Mutex, watch};

use crate::{AppState, set_scanning};

/// Longest name announced: one DNS label.
const MAX_NAME: usize = 63;

/// The server, or why it does not run.
#[derive(Default)]
struct Server {
    running: Option<(Config, Running)>,
    error: Option<StartError>,
}

/// AirScan's state, managed by Tauri.
#[derive(Default)]
pub struct AirScanState(Mutex<Server>);

/// What the settings card shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AirScanView {
    running: bool,
    /// The name other devices show.
    name: String,
    port: u16,
    /// Other devices find it by themselves; else its address has to be typed in there.
    announced: bool,
    /// Why it does not run, in the user's language.
    error: Option<String>,
}

impl Server {
    /// Makes the server what `want` says: a running one that fits stays (a job may run), another
    /// is stopped first; `None` stops it. Returns the new server's scans to follow.
    async fn apply(
        &mut self,
        core: &Arc<Core>,
        dir: &Path,
        want: Option<Config>,
    ) -> Option<watch::Receiver<bool>> {
        if let (Some((cfg, _)), Some(want)) = (&self.running, &want)
            && cfg == want
        {
            return None;
        }
        self.error = None;
        if let Some((_, r)) = self.running.take() {
            r.stop().await;
            core.log().info("AirScan (eSCL): off");
        }
        let cfg = want?;
        match lectoscan_escl::start(core.clone(), dir, &cfg).await {
            Ok(r) => {
                core.log().info(format!(
                    "AirScan (eSCL): the scanner is offered on the local network, port {}{}",
                    r.port,
                    if r.announced {
                        ""
                    } else {
                        ", not announced (add it by address)"
                    }
                ));
                let scans = r.scans();
                self.running = Some((cfg, r));
                Some(scans)
            }
            Err(e) => {
                core.log().warn(format!("AirScan (eSCL): not offered: {e}"));
                self.error = Some(e);
                None
            }
        }
    }

    fn view(&self) -> AirScanView {
        let r = self.running.as_ref();
        AirScanView {
            running: r.is_some(),
            name: r.map(|(c, _)| c.name.clone()).unwrap_or_default(),
            port: r.map_or(0, |(_, r)| r.port),
            announced: r.is_some_and(|(_, r)| r.announced),
            error: self.error.as_ref().map(|e| match e {
                StartError::PortTaken(p) => {
                    tf("settings.airscan.port_taken", &[("port", &p.to_string())])
                }
                StartError::Other(e) => tf("settings.auto.failed", &[("error", e)]),
            }),
        }
    }
}

/// This computer's name as its network knows it, without a domain.
fn computer_name() -> Option<String> {
    #[cfg(windows)]
    let name = std::env::var("COMPUTERNAME").ok();
    #[cfg(target_os = "macos")]
    let name = std::process::Command::new("/usr/sbin/scutil")
        .args(["--get", "LocalHostName"])
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok());
    #[cfg(not(any(windows, target_os = "macos")))]
    let name = std::fs::read_to_string("/proc/sys/kernel/hostname").ok();
    name
}

/// The name other devices show: the scanner, and which Lectoscan offers it, since the service or
/// another computer may offer one too.
fn device_name(model: Option<&str>, computer: Option<&str>) -> String {
    let model = model.unwrap_or("ScanSnap");
    let computer = computer
        .and_then(|c| c.trim().split('.').next())
        .filter(|c| !c.is_empty() && *c != "localhost" && !c.contains(char::is_control));
    let Some(computer) = computer else {
        return format!("{model} (Lectoscan)");
    };
    let mut end = computer
        .len()
        .min(MAX_NAME - format!("{model} (Lectoscan, )").len());
    while !computer.is_char_boundary(end) {
        end -= 1;
    }
    format!("{model} (Lectoscan, {})", &computer[..end])
}

/// How the settings want the server; `None`: off. Only the local network gets in, as with the
/// service.
fn config(core: &Core, s: &AirScan) -> Option<Config> {
    if !s.on {
        return None;
    }
    #[cfg_attr(not(feature = "fake"), allow(unused_mut))]
    let mut cfg = Config {
        bind: None,
        port: (s.port != 0).then_some(s.port),
        name: device_name(core.model().map(|m| m.name), computer_name().as_deref()),
        any_source: false,
        announce: true,
    };
    #[cfg(feature = "fake")]
    crate::dev::keep_airscan_here(&mut cfg);
    Some(cfg)
}

/// Starts or stops AirScan as the settings say.
pub async fn apply(app: &AppHandle) {
    let core = app.state::<AppState>().core.clone();
    let st = app.state::<AirScanState>();
    // under the lock: of two changes in a row the later one's settings count
    let mut server = st.0.lock().await;
    let want = config(&core, &core.settings().airscan);
    if let Some(scans) = server.apply(&core, &AppDirs::standard().base, want).await {
        tauri::async_runtime::spawn(follow(app.clone(), scans));
    }
}

/// Stops AirScan (quitting).
pub async fn stop(app: &AppHandle) {
    let st = app.state::<AirScanState>();
    let running = st.0.lock().await.running.take();
    if let Some((_, r)) = running {
        r.stop().await;
    }
}

/// Whether another device's scan runs or waits to be fetched: no update now.
pub fn job_open(app: &AppHandle) -> bool {
    app.try_state::<AirScanState>().is_some_and(|st| {
        st.0.try_lock()
            .is_ok_and(|s| s.running.as_ref().is_some_and(|(_, r)| r.open()))
    })
}

/// Shows the jobs' scans in the windows' status, until the server is gone.
async fn follow(app: AppHandle, mut scans: watch::Receiver<bool>) {
    let core = app.state::<AppState>().core.clone();
    while scans.changed().await.is_ok() {
        if *scans.borrow_and_update() {
            set_scanning(&app, true);
        } else if !core.is_scanning() {
            // a scan started right after it shows itself and ends itself
            set_scanning(&app, false);
        }
    }
}

#[tauri::command]
pub async fn airscan_get(st: State<'_, AirScanState>) -> Result<AirScanView, String> {
    Ok(st.0.lock().await.view())
}

/// Stores the switch and the port (0: the usual one, or a free one), then starts or stops.
#[tauri::command]
pub async fn airscan_set(
    app: AppHandle,
    st: State<'_, AirScanState>,
    on: bool,
    port: i64,
) -> Result<AirScanView, String> {
    let port = u16::try_from(port).map_err(|_| t("settings.auto.bad_port"))?;
    let core = app.state::<AppState>().core.clone();
    let mut s = core.settings();
    s.airscan = AirScan { on, port };
    core.set_settings(s)?;
    apply(&app).await;
    Ok(st.0.lock().await.view())
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;
    use std::path::PathBuf;
    use std::time::Duration;

    use lectoscan_app::secrets::MemoryStore;
    use lectoscan_net::fake::{FakeHandle, FakeScanner};
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    use tokio::net::TcpStream;

    use super::*;

    const IDENTITY: &str = r#"{
  "host_id": "1122334455667788",
  "host_mac": "020000000001",
  "host_port": 55265,
  "json_calls": [
    {"sub": "0x0410", "request": {"current_user_id": "user-1"}},
    {"sub": "0x0610", "request": {"prof_id": "prof-1"}}
  ]
}"#;

    async fn rig(name: &str) -> (Arc<Core>, FakeHandle, PathBuf) {
        let dir =
            std::env::temp_dir().join(format!("lectoscan-airscan-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("identity.json"), IDENTITY).unwrap();
        std::fs::write(
            dir.join("settings.json"),
            serde_json::json!({"folder": dir.join("out"), "language": "en"}).to_string(),
        )
        .unwrap();
        let (ep, h) = FakeScanner::start().await;
        let core = Core::with_endpoint(AppDirs { base: dir.clone() }, ep)
            .with_secret_store(Arc::new(MemoryStore::default()));
        (Arc::new(core), h, dir)
    }

    /// On this computer only and not announced: tests never touch the network or the firewall.
    fn here(port: Option<u16>) -> Config {
        Config {
            bind: Some(Ipv4Addr::LOCALHOST.into()),
            port,
            name: "ScanSnap iX1600 (Lectoscan, TEST)".to_owned(),
            any_source: false,
            announce: false,
        }
    }

    /// One request; the status and the whole answer.
    async fn http(port: u16, method: &str, path: &str, body: &str) -> (u16, String) {
        let mut s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let req = format!(
            "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\
             Content-Length: {}\r\n\r\n{body}",
            body.len()
        );
        s.write_all(req.as_bytes()).await.unwrap();
        let mut raw = Vec::new();
        s.read_to_end(&mut raw).await.unwrap();
        let text = String::from_utf8_lossy(&raw).into_owned();
        (text[9..12].parse().unwrap(), text)
    }

    const JOB: &str = "<scan:ScanSettings xmlns:scan=\"http://schemas.hp.com/imaging/escl/2011/05/03\" \
         xmlns:pwg=\"http://www.pwg.org/schemas/2010/12/sm\"><pwg:InputSource>Feeder</pwg:InputSource>\
         <scan:DocumentFormatExt>image/jpeg</scan:DocumentFormatExt>\
         <scan:XResolution>150</scan:XResolution></scan:ScanSettings>";

    fn location(answer: &str) -> String {
        let l = answer
            .lines()
            .find(|l| l.to_ascii_lowercase().starts_with("location:"))
            .unwrap();
        l[l.find("/eSCL").unwrap()..].trim().to_owned()
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_switch_starts_and_stops_it_live() {
        let (core, _h, dir) = rig("switch").await;
        let mut s = Server::default();
        assert!(s.apply(&core, &dir, None).await.is_none());
        assert_eq!((s.view().running, s.view().error), (false, None));
        assert!(!dir.join(lectoscan_escl::STATE_FILE).exists());

        assert!(s.apply(&core, &dir, Some(here(Some(0)))).await.is_some());
        let v = s.view();
        assert!(v.running && !v.announced && v.error.is_none());
        let (status, caps) = http(v.port, "GET", "/eSCL/ScannerCapabilities", "").await;
        assert_eq!(status, 200);
        assert!(caps.contains("ScanSnap iX1600 (Lectoscan, TEST)"));

        s.apply(&core, &dir, None).await;
        assert!(!s.view().running);
        // the system may take a moment to close the port, or lend it to another test for one
        let mut closed = false;
        for _ in 0..100 {
            closed = TcpStream::connect(("127.0.0.1", v.port)).await.is_err();
            if closed {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        assert!(closed);
        // on again: the same scanner to other devices
        s.apply(&core, &dir, Some(here(Some(0)))).await;
        let (_, again) = http(s.view().port, "GET", "/eSCL/ScannerCapabilities", "").await;
        let uuid = |x: &str| x.split("<scan:UUID>").nth(1).unwrap()[..36].to_owned();
        assert_eq!(uuid(&caps), uuid(&again));
        s.apply(&core, &dir, None).await;
        // the log names no address and no computer
        let log = core.log().text();
        assert!(log.contains("AirScan (eSCL): the scanner is offered"));
        assert!(!log.contains("TEST") && !log.contains("127.0.0.1"), "{log}");
        core.shutdown().await;
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_taken_port_is_said_and_tried_again() {
        let (core, _h, dir) = rig("taken").await;
        let other = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = other.local_addr().unwrap().port();
        let mut s = Server::default();
        assert!(s.apply(&core, &dir, Some(here(Some(port)))).await.is_none());
        let v = s.view();
        assert!(!v.running);
        assert_eq!(
            v.error.unwrap(),
            tf(
                "settings.airscan.port_taken",
                &[("port", &port.to_string())]
            )
        );
        drop(other);
        // a test beside this one can get the free port for a moment
        let mut open = None;
        for _ in 0..50 {
            open = s.apply(&core, &dir, Some(here(Some(port)))).await;
            if open.is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert!(open.is_some(), "{:?}", s.view().error);
        assert_eq!((s.view().port, s.view().error), (port, None));
        s.apply(&core, &dir, None).await;
        core.shutdown().await;
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_job_reaches_its_device_only_and_other_settings_do_not_cut_it() {
        let (core, h, dir) = rig("job").await;
        h.pages(2);
        h.feed_delay(Duration::from_millis(300));
        let mut s = Server::default();
        let mut scans = s.apply(&core, &dir, Some(here(Some(0)))).await.unwrap();
        let port = s.view().port;
        let (status, made) = http(port, "POST", "/eSCL/ScanJobs", JOB).await;
        assert_eq!(status, 201);
        assert!(*scans.borrow_and_update());
        // settings applied again in the middle of it (a backup taken over): the same server
        assert!(s.apply(&core, &dir, Some(here(Some(0)))).await.is_none());
        assert_eq!(s.view().port, port);
        assert!(s.running.as_ref().unwrap().1.open());
        let next = format!("{}/NextDocument", location(&made));
        for _ in 0..2 {
            assert_eq!(http(port, "GET", &next, "").await.0, 200);
        }
        assert_eq!(http(port, "GET", &next, "").await.0, 404);
        assert!(!*scans.borrow_and_update());
        assert!(!s.running.as_ref().unwrap().1.open());
        // nothing saved, nothing in the list of saved documents, no page kept
        assert!(!dir.join("out").exists());
        assert!(core.recent_entries().is_empty());
        for _ in 0..100 {
            if core.held_pages() == 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(core.held_pages(), 0);
        s.apply(&core, &dir, None).await;
        core.shutdown().await;
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn off_by_default_and_local_only() {
        let (core, _h, dir) = rig("config").await;
        assert_eq!(config(&core, &core.settings().airscan), None);
        let cfg = config(&core, &AirScan { on: true, port: 0 }).unwrap();
        assert!(!cfg.any_source);
        assert_eq!(cfg.port, None);
        let cfg = config(
            &core,
            &AirScan {
                on: true,
                port: 8090,
            },
        )
        .unwrap();
        assert_eq!(cfg.port, Some(8090));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn names_tell_two_lectoscans_apart() {
        let n = |c: Option<&'static str>| device_name(Some("ScanSnap iX1600"), c);
        assert_eq!(n(Some("OFFICE")), "ScanSnap iX1600 (Lectoscan, OFFICE)");
        assert_eq!(
            n(Some("office.example.org\n")),
            "ScanSnap iX1600 (Lectoscan, office)"
        );
        for none in [None, Some(""), Some(" \n"), Some("localhost")] {
            assert_eq!(n(none), "ScanSnap iX1600 (Lectoscan)");
        }
        assert_eq!(device_name(None, Some("A")), "ScanSnap (Lectoscan, A)");
        // never longer than a DNS label, never cut inside a character
        let long = device_name(Some("ScanSnap iX1600"), Some(&"ä".repeat(60)));
        assert!(long.len() <= MAX_NAME && long.ends_with("ä)"), "{long}");
        assert_ne!(n(Some("A")), lectoscan_escl::DEFAULT_NAME);
    }
}
