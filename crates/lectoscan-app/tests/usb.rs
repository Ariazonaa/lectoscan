//! The app with a scanner on USB (the simulated one): no pairing, PC and button scans through the
//! page pipeline, and when Wi-Fi is used instead.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use lectoscan_app::core::{AppDirs, Connection, Core, PanelSync, Poll};
use lectoscan_app::i18n::{t, tf};
use lectoscan_app::usb::Port;
use lectoscan_net::fake::FakeScanner;
use lectoscan_net::{Error, Trigger};
use lectoscan_usb::UsbScanner;
use lectoscan_usb::fake::{Fake, State};

const IDENTITY: &str = r#"{
  "host_id": "1122334455667788",
  "host_mac": "020000000001",
  "host_port": 0,
  "json_calls": [
    {"sub": "0x0410", "request": {"current_user_id": "aaaabbbbccccddddeeeeffff00001111"}},
    {"sub": "0x0610", "request": {"prof_id": "99998888777766665555444433332222"}}
  ]
}"#;

/// A port with the simulated scanner, unless it is unplugged or may not be used.
#[derive(Default)]
struct Plug {
    scanner: Fake,
    unplugged: AtomicBool,
    denied: AtomicBool,
    shared: AtomicBool,
}

impl Port for Plug {
    fn present(&self) -> bool {
        !self.unplugged.load(Ordering::SeqCst)
    }

    fn open(&self) -> Option<Result<UsbScanner, Error>> {
        if !self.present() {
            return None;
        }
        if self.denied.load(Ordering::SeqCst) {
            let e = std::io::ErrorKind::PermissionDenied.into();
            return Some(Err(Error::Unreachable(e)));
        }
        Some(self.scanner.connect())
    }

    fn shared(&self) -> bool {
        self.shared.load(Ordering::SeqCst)
    }

    fn names(&self) -> Vec<&'static str> {
        if self.present() {
            vec!["ScanSnap iX1600"]
        } else {
            Vec::new()
        }
    }
}

fn temp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("lectoscan-usb-app-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(
        d.join("settings.json"),
        r#"{"language": "en", "crop": false, "auto_rotate": false, "drop_blank": false}"#,
    )
    .unwrap();
    d
}

fn sheets(n: usize) -> State {
    State {
        sheets: std::iter::repeat_n((900, 900), n).collect(),
        user_id: "0123456789abcdef0123456789abcdef".into(),
        ..State::default()
    }
}

/// An app that was never set up, with this scanner plugged in. It must not search the network
/// of the computer the tests run on: without an identity it never does.
fn plugged(name: &str, state: State) -> (Core, Arc<Plug>, PathBuf) {
    let dir = temp(name);
    let plug = Arc::new(Plug {
        scanner: Fake::new(state),
        ..Plug::default()
    });
    let core = Core::new(AppDirs { base: dir.clone() }).with_usb(plug.clone());
    (core, plug, dir)
}

#[tokio::test(flavor = "multi_thread")]
async fn scans_without_any_setup() {
    let (core, plug, dir) = plugged("scan", sheets(2));
    assert!(core.usb_present() && !core.has_identity());
    let c = core.connect().await;
    assert_eq!(c, Connection::Connected);
    assert_eq!(
        core.connection_text(&c),
        tf("status.connected_usb", &[("model", "ScanSnap iX1600")])
    );
    assert_eq!(core.poll().await, Ok(Poll::Idle));
    assert_eq!(core.paper_loaded(), Some(true));
    assert_eq!(core.sync_panel().await, PanelSync::Idle);

    let r = core.scan(Trigger::Pc).await;
    assert_eq!((r.pages.len(), r.error), (4, None));
    let order: Vec<_> = r.pages.iter().map(|p| (p.id, p.rotate)).collect();
    let mut s = core.settings();
    s.folder = dir.join("out");
    core.set_settings(s).unwrap();
    let saved = core.save_pdf(&order, None).await.unwrap().path.unwrap();
    assert!(saved.starts_with(&dir) && saved.metadata().unwrap().len() > 1000);

    // the connection is still good after it
    assert_eq!(core.poll().await, Ok(Poll::Idle));
    assert_eq!(core.paper_loaded(), Some(false));
    let r = core.scan(Trigger::Pc).await;
    assert!(r.pages.is_empty() && r.error.is_some());
    plug.scanner.state().sheets = [(900, 900)].into();
    assert_eq!(core.scan(Trigger::Pc).await.pages.len(), 2);
    core.shutdown().await;
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn one_press_of_the_button_is_one_scan() {
    let (core, plug, dir) = plugged("button", sheets(1));
    core.connect().await;
    assert_eq!(core.poll().await, Ok(Poll::Idle));
    plug.scanner.state().button = true;
    assert_eq!(core.poll().await, Ok(Poll::Button));
    assert_eq!(core.scan(Trigger::Button).await.pages.len(), 2);
    // still held, or not cleared by the scanner
    assert_eq!(core.poll().await, Ok(Poll::Idle));
    plug.scanner.state().button = false;
    assert_eq!(core.poll().await, Ok(Poll::Idle));
    plug.scanner.state().button = true;
    assert_eq!(core.poll().await, Ok(Poll::Button));
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn signs_in_again_soon_when_the_scanner_was_not_ready() {
    let mut state = sheets(1);
    state.faults = vec![(0x1d, 0, (5, 0x26, 0x00))];
    let (core, plug, dir) = plugged("not-ready", state);
    assert_eq!(core.connect().await, Connection::Connected);
    assert_eq!(plug.scanner.state().signed_in, None);
    let start = std::time::Instant::now();
    while plug.scanner.state().signed_in.is_none() {
        assert!(start.elapsed().as_secs() < 20, "its button stays locked");
        assert_eq!(core.poll().await, Ok(Poll::Idle));
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn pulled_out_and_plugged_in_again() {
    let (core, plug, dir) = plugged("unplug", sheets(1));
    assert_eq!(core.connect().await, Connection::Connected);
    plug.unplugged.store(true, Ordering::SeqCst);
    plug.scanner.state().gone = true;
    assert!(core.poll().await.is_err());
    // never set up over Wi-Fi: the setup is what is left
    assert_eq!(core.connect().await, Connection::NotPaired);
    plug.unplugged.store(false, Ordering::SeqCst);
    *plug.scanner.state() = sheets(1);
    assert_eq!(core.connect().await, Connection::Connected);
    assert_eq!(core.scan(Trigger::Pc).await.pages.len(), 2);
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn says_what_to_do_when_usb_does_not_work() {
    let mut state = sheets(1);
    state.wifi = 0xd0;
    let (core, plug, dir) = plugged("why", state);
    assert_eq!(
        core.connect().await,
        Connection::Failed(t("net.wifi_on")),
        "its Wi-Fi is on"
    );
    plug.denied.store(true, Ordering::SeqCst);
    assert_eq!(core.connect().await, Connection::Failed(t("usb.no_access")));

    // Wi-Fi switched on while connected: the scan says so and the next try looks again
    plug.denied.store(false, Ordering::SeqCst);
    plug.scanner.state().wifi = 0;
    assert_eq!(core.connect().await, Connection::Connected);
    plug.scanner.state().wifi = 0xd0;
    plug.scanner.state().faults = vec![(0x31, 0, (3, 0x80, 0x33))];
    let error = core.scan(Trigger::Pc).await.error.unwrap();
    assert!(error.contains(&t("net.wifi_on")), "{error}");
    assert_eq!(core.connect().await, Connection::Failed(t("net.wifi_on")));
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn wifi_is_used_while_the_scanners_wifi_is_on() {
    let dir = temp("both");
    std::fs::write(dir.join("identity.json"), IDENTITY).unwrap();
    let (ep, h) = FakeScanner::start().await;
    let mut state = sheets(1);
    state.wifi = 0xe0;
    let plug = Arc::new(Plug {
        scanner: Fake::new(state),
        ..Plug::default()
    });
    let core = Core::with_endpoint(AppDirs { base: dir.clone() }, ep).with_usb(plug.clone());
    let c = core.connect().await;
    assert!(
        matches!(c, Connection::Connected | Connection::ProfileMissing),
        "{c:?}"
    );
    assert!(!core.connection_text(&Connection::Connected).contains("USB"));
    core.shutdown().await;
    // switched off on the scanner: over USB from now on, with the pairing left alone
    plug.scanner.state().wifi = 0;
    assert_eq!(core.connect().await, Connection::Connected);
    assert!(core.connection_text(&Connection::Connected).contains("USB"));
    assert_eq!(core.scan(Trigger::Pc).await.pages.len(), 2);
    drop(h);
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_button_takes_the_profile_chosen_on_the_panel() {
    let (core, plug, dir) = plugged("panel", sheets(1));
    let mut s = core.settings();
    s.panel_profiles = true;
    let other = s.profiles.iter().position(|p| p.id != s.profile).unwrap();
    s.profiles[other].panel_id = "00112233445566778899aabbccddeeff".into();
    let id = s.profiles[other].id.clone();
    core.set_settings(s).unwrap();
    core.connect().await;
    assert!(plug.scanner.state().signed_in.is_some());
    assert_eq!(core.poll_pause(), lectoscan_app::usb::POLL);

    plug.scanner.state().chosen = "00112233445566778899AABBCCDDEEFF".into();
    let r = core.scan(Trigger::Button).await;
    assert_eq!((r.pages.len(), r.profile), (2, id.clone()));
    assert_eq!(plug.scanner.state().panel_mode, Some(5), "free again");

    // one of another computer: the profile stays
    plug.scanner.state().chosen = "ffffffffffffffffffffffffffffffff".into();
    plug.scanner.state().sheets = [(900, 900)].into();
    assert_eq!(core.scan(Trigger::Button).await.profile, id);
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn signs_in_again_when_the_scanner_wakes_up() {
    let (core, plug, dir) = plugged("wake", sheets(1));
    core.connect().await;
    plug.scanner.state().signed_in = None;
    plug.scanner.state().asleep = true;
    core.poll().await.unwrap();
    assert_eq!(plug.scanner.state().signed_in, None);
    plug.scanner.state().asleep = false;
    core.poll().await.unwrap();
    assert!(plug.scanner.state().signed_in.is_some());
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_press_while_a_document_is_saved_scans_the_next_stack() {
    let (core, plug, dir) = plugged("saving", sheets(1));
    core.connect().await;
    let press = async || {
        core.scan(Trigger::Pc).await;
        // let go again before the saving is over, as people do
        core.while_watching(async {
            plug.scanner.state().button = true;
            tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
            plug.scanner.state().button = false;
            tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
        })
        .await;
    };
    press().await;
    plug.scanner.state().sheets = [(900, 900)].into();
    assert_eq!(core.poll().await, Ok(Poll::Button));
    assert_eq!(core.scan(Trigger::Button).await.pages.len(), 2);
    assert_eq!(core.poll().await, Ok(Poll::Idle), "once");
    // no paper: nothing to scan
    plug.scanner.state().sheets = [(900, 900)].into();
    press().await;
    assert_eq!(core.poll().await, Ok(Poll::Idle));
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_chosen_scanner_is_used_and_no_other() {
    let (core, plug, dir) = plugged("chosen", sheets(1));
    assert_eq!(core.usb_names(), ["ScanSnap iX1600"]);
    assert_eq!(core.connect().await, Connection::Connected);

    // Wi-Fi only: the one plugged in does not count (and nothing is paired)
    core.choose_scanner("wifi", None).await.unwrap();
    assert_eq!(core.connect().await, Connection::NotPaired);
    assert!(!core.usb_present() && !core.is_set_up());

    // another one than what is plugged in: said, not replaced
    core.choose_scanner("usb:ScanSnap iX500", None)
        .await
        .unwrap();
    let missing = tf("usb.not_plugged", &[("model", "ScanSnap iX500")]);
    assert_eq!(core.connect().await, Connection::Failed(missing));

    core.choose_scanner("usb:ScanSnap iX1600", None)
        .await
        .unwrap();
    assert_eq!(core.connect().await, Connection::Connected);
    core.shutdown().await;
    plug.unplugged.store(true, Ordering::SeqCst);
    assert!(matches!(core.connect().await, Connection::Failed(_)));

    // back to the first one found; nonsense counts as that
    plug.unplugged.store(false, Ordering::SeqCst);
    core.choose_scanner("nonsense", None).await.unwrap();
    assert_eq!(core.settings().use_scanner, "");
    assert_eq!(core.connect().await, Connection::Connected);

    // another address may be another model: what was known of the last one goes
    std::fs::write(dir.join("model.json"), "{\"model\": \"iX500\"}").unwrap();
    let ip = "192.0.2.7".parse().unwrap();
    core.choose_scanner("wifi", Some(ip)).await.unwrap();
    assert_eq!(core.scanner_ip(), Some(ip));
    assert!(!dir.join("model.json").exists());
    // typing another address means another scanner, the same one does not
    let chosen = core.settings().use_scanner;
    assert!(chosen.starts_with("wifi:"), "{chosen}");
    core.set_address(Some(ip)).unwrap();
    assert_eq!(core.settings().use_scanner, chosen);
    core.set_address(Some("192.0.2.8".parse().unwrap()))
        .unwrap();
    assert_eq!(core.settings().use_scanner, "wifi");
    let _ = std::fs::remove_dir_all(dir);
}

/// A scanner whose driver does not come back while connecting.
struct Hangs(std::sync::Mutex<std::sync::mpsc::Receiver<()>>);

impl Port for Hangs {
    fn present(&self) -> bool {
        true
    }

    fn open(&self) -> Option<Result<UsbScanner, Error>> {
        let _ = self.0.lock().unwrap().recv();
        None
    }
}

#[tokio::test]
async fn the_log_tells_of_a_scan_that_still_waits_for_the_scanner() {
    let dir = temp("asked");
    let (go, wait) = std::sync::mpsc::channel();
    let port = Arc::new(Hangs(std::sync::Mutex::new(wait)));
    let core = Arc::new(Core::new(AppDirs { base: dir.clone() }).with_usb(port));
    let scan = tokio::spawn({
        let core = core.clone();
        async move { core.scan(Trigger::Pc).await }
    });
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    let log = std::fs::read_to_string(dir.join("logs").join("lectoscan.log")).unwrap_or_default();
    drop(go);
    let _ = scan.await;
    assert!(log.contains("scan asked for (from the PC)"), "{log}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_program_that_talks_to_the_scanner_too_is_named_when_it_does_not_answer() {
    for (running, named) in [
        ("PfuSsMon.exe", Some("ScanSnap Manager")),
        ("PfuSshMain.exe", Some("ScanSnap Home")),
        ("", None),
    ] {
        let mut state = sheets(1);
        state.silent = Some(0x31);
        let (core, _, dir) = plugged("rival", state);
        let rivals: Vec<_> = (!running.is_empty())
            .then(|| running.to_owned())
            .into_iter()
            .collect();
        let core = core.with_rivals(move || rivals.clone());
        let error = core.scan(Trigger::Pc).await.error.unwrap();
        match named {
            // the cause comes first
            Some(name) => assert!(error.starts_with(name), "{error}"),
            None => assert!(!error.contains("ScanSnap "), "{error}"),
        }
        // no paper is no reason to look for others
        let (core, _, dir2) = plugged("rival-empty", sheets(0));
        let core = core.with_rivals(|| vec!["PfuSsMon.exe".into()]);
        let error = core.scan(Trigger::Pc).await.error.unwrap();
        assert!(!error.contains("ScanSnap "), "{error}");
        let _ = (std::fs::remove_dir_all(dir), std::fs::remove_dir_all(dir2));
    }
}

/// Said before a scan, not after a long wait; and only where both programs reach the scanner.
#[tokio::test(flavor = "multi_thread")]
async fn a_program_that_talks_to_the_scanner_too_is_named_before_the_scan() {
    let hint = |shared: bool, unplugged: bool, running: &'static str| {
        let (core, plug, dir) = plugged("rival-before", sheets(1));
        plug.shared.store(shared, Ordering::SeqCst);
        plug.unplugged.store(unplugged, Ordering::SeqCst);
        let core = core.with_rivals(move || {
            let running = (!running.is_empty()).then(|| running.to_owned());
            running.into_iter().collect()
        });
        let hint = core.usb_rival();
        let _ = std::fs::remove_dir_all(dir);
        hint
    };
    let said = hint(true, false, "PfuSsMon.exe").unwrap();
    assert!(said.starts_with("ScanSnap Manager"), "{said}");
    assert_eq!(hint(true, false, ""), None);
    // WinUSB lets only one program in; without the scanner nothing gets in the way
    assert_eq!(hint(false, false, "PfuSsMon.exe"), None);
    assert_eq!(hint(true, true, "PfuSsMon.exe"), None);
}

#[tokio::test]
async fn refreshing_the_rival_skips_the_cache_and_repair_excludes_scans() {
    let (core, plug, dir) = plugged("refresh-rival", sheets(1));
    plug.shared.store(true, Ordering::SeqCst);
    let running = AtomicBool::new(true);
    let core = core.with_rivals(move || {
        if running.swap(false, Ordering::SeqCst) {
            vec!["PfuSsMon.exe".into()]
        } else {
            vec![]
        }
    });
    assert!(core.usb_rival().is_some());
    assert!(core.usb_rival().is_some());
    core.forget_usb_rival();
    assert_eq!(core.usb_rival(), None);
    let guard = core.try_scanner_repair().unwrap();
    assert!(core.try_scanner_repair().is_none());
    let scan = core.scan(Trigger::Pc);
    tokio::pin!(scan);
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(30), &mut scan)
            .await
            .is_err()
    );
    assert!(!core.is_scanning());
    drop(guard);
    assert_eq!(scan.await.pages.len(), 2);
    let _ = std::fs::remove_dir_all(dir);
}
