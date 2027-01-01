//! The person cancels a scan, with the simulated scanner of every family: the sheet being read is
//! finished, the pages so far are kept, a silent scanner is waited for some seconds only, and the
//! next scan brings all that is left.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use lectoscan_airscan::fake as airscan;
use lectoscan_app::core::{AppDirs, Connection, Core, Poll, ScanBy, ScanProgress, ScanResult};
use lectoscan_app::i18n::t;
use lectoscan_app::secrets::MemoryStore;
use lectoscan_app::settings::SaneScanner;
use lectoscan_app::usb::Port;
use lectoscan_net::fake::{FakeApproval, FakeHandle, FakeModel, FakeScanner};
use lectoscan_net::{Error, Stop, Trigger};
use lectoscan_usb::UsbScanner;
use lectoscan_usb::fake as usb;

const IDENTITY: &str = r#"{
  "host_id": "1122334455667788",
  "host_mac": "020000000001",
  "host_port": 0,
  "json_calls": [
    {"sub": "0x0410", "request": {"current_user_id": "aaaabbbbccccddddeeeeffff00001111"}},
    {"sub": "0x0610", "request": {"prof_id": "99998888777766665555444433332222"}}
  ]
}"#;

/// Every dialect over the network.
const MODELS: [FakeModel; 6] = [
    FakeModel::Ix1600,
    FakeModel::Ix1500,
    FakeModel::Ix500,
    FakeModel::Ix100,
    FakeModel::Ix1300,
    FakeModel::Ix2500,
];

fn page() -> Vec<u8> {
    let img = image::RgbImage::from_fn(400, 560, |x, y| {
        let print = (40..360).contains(&x) && y % 40 < 6 && y > 40;
        image::Rgb([if print { 20 } else { 250 }; 3])
    });
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90)
        .encode_image(&img)
        .unwrap();
    out
}

fn temp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("lectoscan-stop-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(
        d.join("settings.json"),
        r#"{"language": "en", "crop": false, "auto_rotate": false, "drop_blank": false, "duplex": false}"#,
    )
    .unwrap();
    d
}

/// An app with the network scanner `model`, connected, without paper.
async fn net(model: FakeModel, name: &str) -> (Arc<Core>, FakeHandle, PathBuf) {
    let dir = temp(&format!("{model:?}-{name}"));
    std::fs::write(dir.join("identity.json"), IDENTITY).unwrap();
    let (ep, h) = FakeScanner::start_as(model).await;
    h.images(vec![page()], 400, 560);
    h.pages(0);
    let core = Core::with_endpoint(AppDirs { base: dir.clone() }, ep)
        .with_secret_store(Arc::new(MemoryStore::default()));
    if model == FakeModel::Ix2500 {
        h.ix2500_approval(FakeApproval::After(1));
        core.pair().await.unwrap();
    }
    assert_eq!(core.connect().await, Connection::Connected, "{model:?}");
    (Arc::new(core), h, dir)
}

/// Starts a scan that `stop` ends.
fn start(core: &Arc<Core>, by: ScanBy, stop: &Stop) -> tokio::task::JoinHandle<ScanResult> {
    let (core, stop) = (core.clone(), stop.clone());
    tokio::spawn(async move { core.scan_until(by, &stop, |_| {}).await.unwrap() })
}

async fn until(what: &str, mut done: impl FnMut() -> bool) {
    let limit = Instant::now() + Duration::from_secs(20);
    while !done() {
        assert!(Instant::now() < limit, "never: {what}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

fn kept(r: &ScanResult, what: &str) {
    assert!(r.cancelled && !r.pages.is_empty(), "{what}: {r:?}");
    assert_eq!(r.error, Some(t("scan.cancelled_kept")), "{what}");
}

fn nothing(r: &ScanResult, what: &str) {
    assert!(r.cancelled && r.pages.is_empty(), "{what}: {r:?}");
    assert_eq!(r.error, None, "{what}: no error for what was asked for");
}

/// Waits until the scanner let go of a cancelled scan, then takes the next one.
async fn next(core: &Core, what: &str) -> usize {
    // the iX100 does not know when the stack is over
    let stop = Stop::with_sheet_wait(Duration::from_millis(500));
    let r = core.scan_until(ScanBy::Pc, &stop, |_| {}).await.unwrap();
    assert!(r.error.is_none() && !r.cancelled, "{what}: {r:?}");
    r.pages.len()
}

#[tokio::test(flavor = "multi_thread")]
async fn in_the_middle_of_a_stack_no_page_is_lost() {
    for model in MODELS {
        let what = format!("{model:?}");
        let (core, h, dir) = net(model, "stack").await;
        h.pages(5);
        h.feed_delay(Duration::from_millis(250));
        let stop = Stop::default();
        let scan = start(&core, ScanBy::Pc, &stop);
        until("the second sheet", || h.sheets_fed() == 2).await;
        assert!(stop.ask());
        assert!(!stop.ask(), "a second click");
        let asked = Instant::now();
        let r = scan.await.unwrap();
        assert_eq!(
            r.pages.len() as u32,
            h.sheets_fed(),
            "{what}: every sheet fed"
        );
        // the iX100 is fed by hand; the others pull the stack through by themselves
        let by_hand = model == FakeModel::Ix100;
        if by_hand {
            kept(&r, &what);
        } else {
            assert!(!r.cancelled && r.error.is_none(), "{what}: {r:?}");
            assert_eq!(h.pages_left(), 0, "{what}: to the end");
        }
        // far less than what the scanner has to be silent for; a busy computer takes its time
        assert!(asked.elapsed() < Duration::from_secs(30), "{what}");
        assert!(!core.is_scanning());
        assert_eq!(core.poll().await, Ok(Poll::Idle), "{what}");
        h.feed_delay(Duration::ZERO);
        // a click that comes late means this scan, not the next one
        stop.ask();
        if !by_hand {
            h.pages(2);
        }
        let left = h.pages_left();
        assert!(left >= 2, "{what}: {left}");
        assert_eq!(next(&core, &what).await as u32, left, "{what}");
        core.shutdown().await;
        let _ = std::fs::remove_dir_all(dir);
    }
}

async fn silent(model: FakeModel) {
    let what = format!("{model:?}");
    let (core, h, dir) = net(model, "silent").await;
    h.pages(6);
    h.feed_delay(Duration::from_millis(400));
    let stop = Stop::default();
    let scan = start(&core, ScanBy::Pc, &stop);
    until("the second sheet", || h.sheets_fed() == 2).await;
    // the iX2500 counts a sheet when it can be fetched
    if model == FakeModel::Ix2500 {
        h.stall_on(0xE0);
    } else {
        h.stall_on(0x28);
    }
    stop.ask();
    let asked = Instant::now();
    // the iX1600 does not even answer when it is told to let go
    let deaf = model == FakeModel::Ix1600;
    if deaf {
        tokio::time::sleep(Duration::from_secs(2)).await;
        h.stall_on(0xD6);
    }
    let r = scan.await.unwrap();
    kept(&r, &what);
    assert!(
        asked.elapsed() < Duration::from_secs(9),
        "{what}: free after {:?}",
        asked.elapsed()
    );
    assert!(!core.is_scanning());
    assert_eq!(core.poll().await, Ok(Poll::Idle), "{what}: nothing starts");
    if deaf {
        // the next scan waits for the scanner; that one can be cancelled too, at once
        let stop = Stop::default();
        let scan = start(&core, ScanBy::Pc, &stop);
        tokio::time::sleep(Duration::from_millis(200)).await;
        stop.ask();
        let asked = Instant::now();
        nothing(&scan.await.unwrap(), &what);
        assert!(asked.elapsed() < Duration::from_secs(1), "{what}");
    }
    h.clear_stall();
    h.feed_delay(Duration::ZERO);
    // told to let go, an iX1500 and an iX1600 pull the rest through
    let through = matches!(model, FakeModel::Ix1500 | FakeModel::Ix1600);
    if through {
        until("let go", || h.pages_left() == 0).await;
        h.pages(3);
    }
    let n = next(&core, &what).await as u32;
    assert!(n >= 2, "{what}: {n}");
    assert_eq!(h.pages_left(), 0, "{what}");
    if !through {
        assert_eq!(h.sheets_fed(), 6, "{what}: all of it");
    }
    core.shutdown().await;
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_silent_scanner_is_not_waited_for() {
    let all: Vec<_> = MODELS
        .into_iter()
        .map(|m| tokio::spawn(silent(m)))
        .collect();
    for one in all {
        one.await.unwrap();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn while_connecting_the_app_is_free_soon() {
    let (core, h, dir) = net(FakeModel::Ix1600, "connecting").await;
    core.shutdown().await;
    h.pages(2);
    h.stall_control(0x11);
    let stop = Stop::default();
    let scan = start(&core, ScanBy::Pc, &stop);
    tokio::time::sleep(Duration::from_millis(300)).await;
    stop.ask();
    let asked = Instant::now();
    nothing(&scan.await.unwrap(), "connecting");
    assert!(
        asked.elapsed() < Duration::from_secs(5),
        "{:?}",
        asked.elapsed()
    );
    let log = core.log().lines().join("\n");
    assert!(log.contains("scan cancelled before a page"), "{log}");
    assert!(!log.contains("scan failed"), "{log}");
    h.stall_control(0);
    assert_eq!(next(&core, "after connecting").await, 2);
    core.shutdown().await;
    let _ = std::fs::remove_dir_all(dir);
}

/// The iX1600 shows the press of its button until a scan ran: the cancelled one does not start
/// again by itself.
#[tokio::test(flavor = "multi_thread")]
async fn a_cancelled_button_scan_stays_cancelled() {
    let (core, h, dir) = net(FakeModel::Ix1600, "button").await;
    h.pages(2);
    h.button_after(Duration::ZERO);
    assert_eq!(core.poll().await, Ok(Poll::Button));
    let stop = Stop::default();
    stop.ask();
    let states = Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = states.clone();
    let r = core
        .scan_until(ScanBy::Button, &stop, move |p| seen.lock().unwrap().push(p))
        .await
        .unwrap();
    nothing(&r, "button");
    let told = states.lock().unwrap().contains(&ScanProgress::Scanning);
    assert!(!told, "never told as a running scan");
    assert_eq!(core.poll().await, Ok(Poll::Idle));
    assert_eq!(h.sheets_fed(), 0);

    // not even connected when it is cancelled: the press is answered later
    h.button_after(Duration::ZERO);
    core.shutdown().await;
    h.stall_control(0x11);
    let stop = Stop::default();
    let scan = start(&core, ScanBy::Button, &stop);
    tokio::time::sleep(Duration::from_millis(200)).await;
    stop.ask();
    nothing(&scan.await.unwrap(), "button while connecting");
    h.stall_control(0);
    assert_eq!(core.connect().await, Connection::Connected);
    for _ in 0..3 {
        assert_eq!(core.poll().await, Ok(Poll::Idle));
    }
    // a press after that is a new one
    h.button_after(Duration::ZERO);
    assert_eq!(core.poll().await, Ok(Poll::Button));
    assert_eq!(core.scan(Trigger::Button).await.pages.len(), 2);
    core.shutdown().await;
    let _ = std::fs::remove_dir_all(dir);
}

/// A jam while it is being cancelled: somebody has to take the paper out.
#[tokio::test(flavor = "multi_thread")]
async fn an_error_of_the_scanner_is_still_told() {
    let (core, h, dir) = net(FakeModel::Ix1600, "jam").await;
    h.pages(3);
    h.jam_after(1);
    h.feed_delay(Duration::from_millis(300));
    let stop = Stop::default();
    let scan = start(&core, ScanBy::Pc, &stop);
    until("the jam", || {
        h.cdbs().iter().filter(|c| c[0] == 0xE0).count() == 1
    })
    .await;
    stop.ask();
    let r = scan.await.unwrap();
    assert!(!r.cancelled && r.error.is_some(), "{r:?}");
    core.shutdown().await;
    let _ = std::fs::remove_dir_all(dir);
}

struct Plug(usb::Fake);

impl Port for Plug {
    fn present(&self) -> bool {
        true
    }
    fn open(&self) -> Option<Result<UsbScanner, Error>> {
        Some(self.0.connect())
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn over_usb_the_sheet_is_finished_and_a_stuck_one_let_go() {
    let dir = temp("usb");
    let stop = Stop::default();
    let fake = usb::Fake::new(usb::State {
        sheets: std::iter::repeat_n((900, 900), 5).collect(),
        user_id: "0123456789abcdef0123456789abcdef".into(),
        stops: Some((1, stop.clone())),
        ..usb::State::default()
    });
    let core = Core::new(AppDirs { base: dir.clone() }).with_usb(Arc::new(Plug(fake.clone())));
    let core = Arc::new(core);
    let r = start(&core, ScanBy::Pc, &stop).await.unwrap();
    kept(&r, "usb");
    assert_eq!((r.pages.len(), fake.state().sheets.len()), (1, 4));

    fake.state().stops = None;
    fake.state().stuck = true;
    let stop = Stop::default();
    let scan = start(&core, ScanBy::Pc, &stop);
    until("a sheet", || fake.state().sheets.len() == 3).await;
    stop.ask();
    let asked = Instant::now();
    nothing(&scan.await.unwrap(), "usb stuck");
    assert!(asked.elapsed() < Duration::from_secs(9));
    fake.state().stuck = false;
    assert_eq!(next(&core, "usb").await, 3);

    // it does not answer at all: the connection is of no use any more, the next scan has a new one
    fake.state().sheets = std::iter::repeat_n((900, 900), 2).collect();
    fake.state().silent = Some(0x31);
    let stop = Stop::default();
    stop.ask();
    nothing(
        &start(&core, ScanBy::Button, &stop).await.unwrap(),
        "usb silent",
    );
    fake.state().silent = None;
    assert_eq!(next(&core, "usb after silence").await, 2);
    core.shutdown().await;
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_network_printer_gets_its_job_taken_back() {
    let dir = temp("airscan");
    let printer = airscan::Printer::start(airscan::State {
        feeder: Some("ScannerAdfLoaded"),
        pages: std::iter::repeat_n(page(), 4).collect(),
        silent: true,
        strict: true,
        ..airscan::State::default()
    })
    .await;
    let core = Arc::new(Core::new(AppDirs { base: dir.clone() }));
    core.choose_sane(Some(SaneScanner::in_network(
        &printer.address(),
        "",
        "Made-up Jet",
    )))
    .await
    .unwrap();
    let stop = Stop::default();
    let scan = start(&core, ScanBy::Pc, &stop);
    until("the job", || printer.state().job).await;
    stop.ask();
    let asked = Instant::now();
    nothing(&scan.await.unwrap(), "airscan");
    // a page being read says nothing: it gets more time than a part that does not come
    assert!(asked.elapsed() < Duration::from_secs(29));
    assert!(printer.tidied().await);
    printer.state().silent = false;
    let n = next(&core, "airscan").await;
    assert!(n >= 3, "{n}");
    core.shutdown().await;
    let _ = std::fs::remove_dir_all(dir);
}

/// The iX100 waits for another sheet after each one: "Finish" ends that wait, and the scan is a
/// complete one.
#[tokio::test(flavor = "multi_thread")]
async fn finishing_the_ix100s_wait_is_no_cancelled_scan() {
    for press in [false, true] {
        let (core, h, dir) = net(FakeModel::Ix100, "finish").await;
        h.pages(1);
        let stop = Stop::default();
        let states = Arc::new(std::sync::Mutex::new(Vec::new()));
        let (seen, c, s) = (states.clone(), core.clone(), stop.clone());
        let scan = tokio::spawn(async move {
            let told = move |p| seen.lock().unwrap().push(p);
            c.scan_until(ScanBy::Button, &s, told).await.unwrap()
        });
        let between = || states.lock().unwrap().last() == Some(&ScanProgress::Between);
        until("waits for a sheet", between).await;
        h.pages(1);
        until("the second sheet", || h.sheets_fed() == 2).await;
        until("waits again", between).await;
        let asked = Instant::now();
        if press {
            h.button_after(Duration::ZERO);
        } else {
            stop.ask();
        }
        let r = scan.await.unwrap();
        // the wait alone would take 30 s
        assert!(asked.elapsed() < Duration::from_secs(20), "{asked:?}");
        assert!(!r.cancelled && r.error.is_none(), "{r:?}");
        assert_eq!(r.pages.len(), 2);
        let s = states.lock().unwrap().clone();
        use ScanProgress::{Between, Scanning};
        assert_eq!(s[..4], [Scanning, Between, Scanning, Between], "{s:?}");
        for _ in 0..3 {
            assert_eq!(core.poll().await, Ok(Poll::Idle), "no scan by itself");
        }
        core.shutdown().await;
        let _ = std::fs::remove_dir_all(dir);
    }
}
