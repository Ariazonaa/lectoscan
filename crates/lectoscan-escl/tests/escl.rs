//! The eSCL server against the test scanner, over HTTP as a client talks to it: capabilities and
//! status, JPEG page by page, one PDF, double-sided, cancelling, an empty feeder, and refusing
//! jobs while the scanner is busy. Every value below is made up.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use lectoscan_app::core::{AppDirs, Core};
use lectoscan_app::secrets::MemoryStore;
use lectoscan_escl::{Config, Running, StartError};
use lectoscan_net::Trigger;
use lectoscan_net::fake::{FakeHandle, FakeModel, FakeScanner};
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

const IDENTITY: &str = r#"{
  "host_id": "1122334455667788",
  "host_mac": "020000000001",
  "host_port": 55265,
  "json_calls": [
    {"sub": "0x0410", "request": {"current_user_id": "user-1"}},
    {"sub": "0x0610", "request": {"prof_id": "prof-1"}}
  ]
}"#;

fn temp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("lectoscan-escl-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A file in the folder [`temp`] made for `name`.
fn temp_file(name: &str, file: &str) -> PathBuf {
    std::env::temp_dir()
        .join(format!("lectoscan-escl-{}-{name}", std::process::id()))
        .join(file)
}

struct Rig {
    core: Arc<Core>,
    h: FakeHandle,
    server: Running,
    dir: PathBuf,
}

async fn start(name: &str) -> Rig {
    start_as(name, FakeModel::Ix1600).await
}

async fn start_as(name: &str, model: FakeModel) -> Rig {
    start_with(name, model, IDENTITY, |c| c).await
}

async fn start_with(
    name: &str,
    model: FakeModel,
    identity: &str,
    more: impl FnOnce(Core) -> Core,
) -> Rig {
    let dir = temp(name);
    std::fs::write(dir.join("identity.json"), identity).unwrap();
    std::fs::write(
        dir.join("settings.json"),
        json!({"folder": dir.join("out"), "language": "en"}).to_string(),
    )
    .unwrap();
    let (ep, h) = FakeScanner::start_as(model).await;
    let core = Core::with_endpoint(AppDirs { base: dir.clone() }, ep)
        .with_secret_store(Arc::new(MemoryStore::default()));
    let core = Arc::new(more(core));
    let cfg = Config {
        bind: Some(IpAddr::V4(Ipv4Addr::LOCALHOST)),
        port: Some(0),
        announce: false,
        ..Config::default()
    };
    let server = lectoscan_escl::start(core.clone(), &dir, &cfg)
        .await
        .unwrap();
    Rig {
        core,
        h,
        server,
        dir,
    }
}

impl Rig {
    async fn stop(self) {
        self.server.stop().await;
        self.core.shutdown().await;
        drop(self.h);
        let _ = std::fs::remove_dir_all(&self.dir);
    }

    async fn get(&self, path: &str) -> Reply {
        http(self.server.port, "GET", path, None).await
    }

    async fn post(&self, xml: &str) -> Reply {
        http(self.server.port, "POST", "/eSCL/ScanJobs", Some(xml)).await
    }

    /// Posts a job and returns its path (from the Location header).
    async fn job(&self, xml: &str) -> String {
        let r = self.post(xml).await;
        assert_eq!(r.status, 201, "job not created");
        let loc = r.headers["location"].clone();
        let prefix = format!("http://127.0.0.1:{}", self.server.port);
        assert!(loc.starts_with(&prefix), "absolute location: {loc}");
        loc[prefix.len()..].to_owned()
    }

    /// Fetches documents until the server says there are no more.
    async fn fetch_all(&self, job: &str) -> Vec<Reply> {
        let mut docs = Vec::new();
        loop {
            let r = self.get(&format!("{job}/NextDocument")).await;
            match r.status {
                200 => docs.push(r),
                404 => return docs,
                s => panic!("unexpected status {s}"),
            }
            assert!(docs.len() < 20, "too many documents");
        }
    }

    async fn status(&self) -> String {
        String::from_utf8(self.get("/eSCL/ScannerStatus").await.body).unwrap()
    }
}

struct Reply {
    status: u16,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

/// One HTTP/1.1 request, as a client sends it, over a fresh connection.
async fn http(port: u16, method: &str, path: &str, body: Option<&str>) -> Reply {
    let mut s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let body = body.unwrap_or("");
    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\
         Content-Type: text/xml\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    s.write_all(req.as_bytes()).await.unwrap();
    let mut raw = Vec::new();
    tokio::time::timeout(Duration::from_secs(90), s.read_to_end(&mut raw))
        .await
        .expect("an answer")
        .unwrap();
    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .expect("a header");
    let head = String::from_utf8_lossy(&raw[..split]).into_owned();
    let mut lines = head.split("\r\n");
    let status = lines
        .next()
        .unwrap()
        .split(' ')
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    let headers = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_owned()))
        .collect();
    Reply {
        status,
        headers,
        body: raw[split + 4..].to_vec(),
    }
}

fn settings(format: &str, mode: &str, duplex: bool) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<scan:ScanSettings xmlns:scan="http://schemas.hp.com/imaging/escl/2011/05/03" xmlns:pwg="http://www.pwg.org/schemas/2010/12/sm">
  <pwg:Version>2.63</pwg:Version>
  <scan:Intent>Document</scan:Intent>
  <pwg:InputSource>Feeder</pwg:InputSource>
  <scan:DocumentFormatExt>{format}</scan:DocumentFormatExt>
  <scan:ColorMode>{mode}</scan:ColorMode>
  <scan:XResolution>150</scan:XResolution>
  <scan:YResolution>150</scan:YResolution>
  <scan:Duplex>{duplex}</scan:Duplex>
</scan:ScanSettings>"#
    )
}

/// Waits until the core holds no pages any more (a job forgets them once done).
async fn wait_released(core: &Core) {
    for _ in 0..200 {
        if core.held_pages() == 0 {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("{} pages still held", core.held_pages());
}

#[tokio::test(flavor = "multi_thread")]
async fn capabilities_and_status() {
    let rig = start("caps").await;
    let r = rig.get("/eSCL/ScannerCapabilities").await;
    assert_eq!(r.status, 200);
    assert_eq!(r.headers["content-type"], "text/xml");
    let caps = String::from_utf8(r.body).unwrap();
    assert!(caps.contains("<scan:AdfDuplexInputCaps>"));
    assert!(caps.contains(&format!(
        "<scan:IconURI>http://127.0.0.1:{}/eSCL/icon.png</scan:IconURI>",
        rig.server.port
    )));
    let st = rig.status().await;
    assert!(st.contains("<pwg:State>Idle</pwg:State>"), "{st}");
    let icon = rig.get("/eSCL/icon.png").await;
    assert_eq!(icon.status, 200);
    assert!(icon.body.starts_with(b"\x89PNG"));
    // nothing else is served
    assert_eq!(rig.get("/").await.status, 404);
    assert_eq!(
        rig.get("/eSCL/ScanJobs/x/../../settings.json").await.status,
        404
    );
    assert_eq!(
        http(rig.server.port, "DELETE", "/eSCL/ScannerStatus", None)
            .await
            .status,
        405
    );
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_client_that_looks_at_the_scanner_counts_as_using_it() {
    let rig = start("using").await;
    assert!(!rig.core.network_client_active());
    rig.status().await;
    assert!(!rig.core.network_client_active(), "a status alone");
    assert_eq!(rig.get("/eSCL/nothing").await.status, 404);
    assert!(!rig.core.network_client_active(), "an unknown path");
    rig.get("/eSCL/ScannerCapabilities").await;
    assert!(rig.core.network_client_active());
    rig.get("/eSCL/ScannerCapabilities").await;
    let log = rig.core.log().lines().join("\n");
    assert_eq!(log.matches("a device opened the scanner").count(), 1);
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_icon_in_a_clients_list_counts_too() {
    let rig = start("using-icon").await;
    rig.get("/eSCL/icon.png").await;
    assert!(rig.core.network_client_active());
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_scan_job_counts_as_using_the_scanner() {
    let rig = start("using-job").await;
    let job = rig.job(&settings("image/jpeg", "RGB24", false)).await;
    assert!(rig.core.network_client_active());
    rig.fetch_all(&job).await;
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn jpeg_one_page_per_request() {
    let rig = start("jpeg").await;
    rig.h.pages(3);
    let job = rig.job(&settings("image/jpeg", "RGB24", false)).await;
    let docs = rig.fetch_all(&job).await;
    assert_eq!(docs.len(), 3);
    for d in &docs {
        assert_eq!(d.headers["content-type"], "image/jpeg");
        assert!(d.body.starts_with(&[0xFF, 0xD8]), "a JPEG");
    }
    let st = rig.status().await;
    assert!(
        st.contains("<pwg:JobState>Completed</pwg:JobState>"),
        "{st}"
    );
    assert!(
        st.contains(&format!("<pwg:JobUri>{job}</pwg:JobUri>")),
        "{st}"
    );
    // the next request for the finished job: still nothing
    assert_eq!(rig.get(&format!("{job}/NextDocument")).await.status, 404);
    wait_released(&rig.core).await;
    // nothing was saved
    assert!(!rig.dir.join("out").exists());
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn pdf_in_one_piece() {
    let rig = start("pdf").await;
    rig.h.pages(2);
    let job = rig
        .job(&settings("application/pdf", "Grayscale8", false))
        .await;
    let docs = rig.fetch_all(&job).await;
    assert_eq!(docs.len(), 1);
    assert_eq!(docs[0].headers["content-type"], "application/pdf");
    assert!(docs[0].body.starts_with(b"%PDF-"));
    assert!(String::from_utf8_lossy(&docs[0].body).contains("/Count 2"));
    wait_released(&rig.core).await;
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn duplex_brings_both_sides() {
    let rig = start("duplex").await;
    rig.h.pages(2);
    let job = rig.job(&settings("image/jpeg", "Grayscale8", true)).await;
    let docs = rig.fetch_all(&job).await;
    // the test scanner's pages are all plain: then none is left out as blank
    assert_eq!(docs.len(), 4);
    wait_released(&rig.core).await;
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn cancel_forgets_the_pages() {
    let rig = start("cancel").await;
    rig.h.pages(3);
    rig.h.feed_delay(Duration::from_millis(300));
    let job = rig.job(&settings("image/jpeg", "RGB24", false)).await;
    let st = rig.status().await;
    assert!(st.contains("<pwg:State>Processing</pwg:State>"), "{st}");
    let r = http(rig.server.port, "DELETE", &job, None).await;
    assert_eq!(r.status, 200);
    assert_eq!(rig.get(&format!("{job}/NextDocument")).await.status, 404);
    let st = rig.status().await;
    assert!(st.contains("<pwg:JobState>Canceled</pwg:JobState>"), "{st}");
    // the scan runs to its end, then its pages are dropped
    tokio::time::sleep(Duration::from_secs(2)).await;
    wait_released(&rig.core).await;
    assert_eq!(
        http(rig.server.port, "DELETE", "/eSCL/ScanJobs/unknown", None)
            .await
            .status,
        404
    );
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn one_job_at_a_time() {
    let rig = start("busy").await;
    rig.h.pages(2);
    rig.h.feed_delay(Duration::from_millis(300));
    let job = rig.job(&settings("image/jpeg", "RGB24", false)).await;
    let second = rig.post(&settings("image/jpeg", "RGB24", false)).await;
    assert_eq!(second.status, 503);
    assert!(second.headers.contains_key("retry-after"));
    assert_eq!(rig.fetch_all(&job).await.len(), 2);
    // done: the next one is taken
    rig.h.pages(1);
    rig.h.feed_delay(Duration::ZERO);
    let next = rig.job(&settings("image/jpeg", "RGB24", false)).await;
    assert_eq!(rig.fetch_all(&next).await.len(), 1);
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn busy_while_another_computer_holds_the_scanner() {
    let rig = start("held").await;
    // the panel shows another user: Lectoscan cannot open a session
    rig.h.not_selected();
    let r = rig.post(&settings("image/jpeg", "RGB24", false)).await;
    assert_eq!(r.status, 503);
    let st = rig.status().await;
    assert!(st.contains("<pwg:State>Stopped</pwg:State>"), "{st}");
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn busy_while_the_scanner_is_off() {
    let rig = start("off").await;
    rig.h.reject_registration();
    let r = rig.post(&settings("image/jpeg", "RGB24", false)).await;
    assert_eq!(r.status, 503);
    let st = rig.status().await;
    assert!(st.contains("<pwg:State>Stopped</pwg:State>"), "{st}");
    // it is back: the next job is taken
    rig.h.accept_registration();
    rig.h.pages(1);
    let job = rig.job(&settings("image/jpeg", "RGB24", false)).await;
    assert_eq!(rig.fetch_all(&job).await.len(), 1);
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_scan_of_the_app_and_a_job_never_mix() {
    let rig = start("app").await;
    rig.h.pages(2);
    rig.h.feed_delay(Duration::from_millis(300));
    let core = rig.core.clone();
    let scan = tokio::spawn(async move { core.scan(Trigger::Pc).await });
    while !rig.core.is_scanning() {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    // the app scans: the job is refused, the app's pages stay the app's
    let r = rig.post(&settings("image/jpeg", "RGB24", false)).await;
    assert_eq!(r.status, 503);
    let own = scan.await.unwrap();
    assert!(!own.pages.is_empty() && own.error.is_none());
    let held = rig.core.held_pages();
    // the job scans: the app is refused, and hears that a scan runs
    rig.h.pages(1);
    let mut scans = rig.server.scans();
    assert!(!*scans.borrow_and_update());
    let job = rig.job(&settings("image/jpeg", "RGB24", false)).await;
    assert!(*scans.borrow_and_update(), "the job's scan is told");
    while !rig.core.is_scanning() {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let refused = rig.core.scan(Trigger::Pc).await;
    assert!(refused.pages.is_empty() && refused.error.is_some());
    assert!(rig.server.open(), "nobody fetched it yet");
    assert_eq!(rig.fetch_all(&job).await.len(), 1);
    assert!(!*scans.borrow_and_update(), "the end is told");
    assert!(!rig.server.open());
    // the job's pages are gone, the app's are all there
    for _ in 0..100 {
        if rig.core.held_pages() == held {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(rig.core.held_pages(), held);
    assert!(own.pages.iter().all(|p| rig.core.page_jpeg(p.id).is_some()));
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn stopping_forgets_what_nobody_fetched() {
    // the app switches the server off and goes on running: no page may stay in memory
    let rig = start("stop-ready").await;
    rig.h.pages(2);
    let job = rig.job(&settings("image/jpeg", "RGB24", false)).await;
    // the first of the two pages is fetched, the scan is over
    assert_eq!(rig.get(&format!("{job}/NextDocument")).await.status, 200);
    assert!(rig.core.held_pages() > 0);
    rig.server.stop().await;
    wait_released(&rig.core).await;
    rig.core.shutdown().await;
    let _ = std::fs::remove_dir_all(&rig.dir);

    // in the middle of a scan: it runs to its end, then its pages go
    let rig = start("stop-scan").await;
    rig.h.pages(2);
    rig.h.feed_delay(Duration::from_millis(300));
    rig.job(&settings("image/jpeg", "RGB24", false)).await;
    let mut scans = rig.server.scans();
    rig.server.stop().await;
    tokio::time::timeout(Duration::from_secs(30), scans.wait_for(|s| !*s))
        .await
        .expect("the scan ends")
        .unwrap();
    wait_released(&rig.core).await;
    assert_eq!(rig.h.sheets_fed(), 2);
    rig.core.shutdown().await;
    let _ = std::fs::remove_dir_all(&rig.dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_taken_port_is_named() {
    let rig = start("port").await;
    let cfg = Config {
        bind: Some(IpAddr::V4(Ipv4Addr::LOCALHOST)),
        port: Some(rig.server.port),
        announce: false,
        ..Config::default()
    };
    match lectoscan_escl::start(rig.core.clone(), &rig.dir, &cfg).await {
        Err(StartError::PortTaken(p)) => assert_eq!(p, rig.server.port),
        Err(e) => panic!("{e}"),
        Ok(_) => panic!("two servers on one port"),
    }
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_scanner_for_one_side_offers_one_side() {
    let rig = start_as("simplex", FakeModel::Ix100).await;
    rig.core.connect().await;
    let caps = String::from_utf8(rig.get("/eSCL/ScannerCapabilities").await.body).unwrap();
    assert!(caps.contains("<scan:AdfSimplexInputCaps>"));
    assert!(!caps.contains("Duplex"), "{caps}");
    // a client that asks for both sides all the same gets the front
    rig.h.pages(1);
    let job = rig.job(&settings("image/jpeg", "RGB24", true)).await;
    assert_eq!(rig.fetch_all(&job).await.len(), 1);
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn paper_put_in_while_the_scanner_is_left_alone_is_not_an_empty_feeder() {
    // a free port, so that its messages can be heard
    let mut identity: serde_json::Value = serde_json::from_str(IDENTITY).unwrap();
    identity["host_port"] = json!(0);
    let after = std::time::Duration::from_millis(300);
    let rig = start_with("rest", FakeModel::Ix1600, &identity.to_string(), |c| {
        std::fs::write(temp_file("rest", "scanner-tells"), "").unwrap();
        c.with_rest_after(after)
    })
    .await;
    rig.h.pages(0);
    rig.core.connect().await;
    for _ in 0..40 {
        rig.core.poll().await.unwrap();
        tokio::time::sleep(after / 15).await;
    }
    let asked = rig.h.cdbs().len();
    rig.core.poll().await.unwrap();
    assert_eq!(rig.h.cdbs().len(), asked, "it is left alone");
    rig.h.pages(1);
    let st = rig.status().await;
    assert!(!st.contains("AdfState"), "not known: {st}");
    // the device that asked woke it
    rig.core.poll().await.unwrap();
    let st = rig.status().await;
    assert!(st.contains("ScannerAdfLoaded"), "{st}");
    rig.stop().await;
}

/// Asks for `path` and goes away after the first bytes of the answer.
async fn torn(port: u16, path: &str) {
    let s = tokio::net::TcpSocket::new_v4().unwrap();
    s.set_recv_buffer_size(8 * 1024).unwrap();
    let mut s = s.connect(([127, 0, 0, 1], port).into()).await.unwrap();
    let req = format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n");
    s.write_all(req.as_bytes()).await.unwrap();
    let mut some = [0; 1000];
    s.read_exact(&mut some).await.unwrap();
    assert!(some.starts_with(b"HTTP/1.1 200"));
    // closed with bytes unread: the server is told at once
}

#[tokio::test(flavor = "multi_thread")]
async fn a_page_cut_off_on_its_way_is_sent_again() {
    // noise: a JPEG larger than what a connection holds on its way
    let (w, h) = (1600, 2200);
    let noisy = |mut seed: u32| {
        let img = image::RgbImage::from_fn(w, h, |_, _| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            image::Rgb([(seed >> 24) as u8, (seed >> 16) as u8, (seed >> 8) as u8])
        });
        let mut out = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 95)
            .encode_image(&img)
            .unwrap();
        out
    };
    for format in ["image/jpeg", "application/pdf"] {
        let rig = start("torn").await;
        rig.h.pages(2);
        rig.h.images((1..=4).map(noisy).collect(), w, h);
        let job = rig.job(&settings(format, "RGB24", false)).await;
        let path = format!("{job}/NextDocument");
        // wait for the scan
        while !rig.status().await.contains("JobTransferring") {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        torn(rig.server.port, &path).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        let docs = rig.fetch_all(&job).await;
        let want = if format == "image/jpeg" { 2 } else { 1 };
        assert_eq!(docs.len(), want, "{format}: nothing is missing");
        assert!(docs[0].body.len() > 1_000_000, "{}", docs[0].body.len());
        if want == 2 {
            assert_ne!(docs[0].body, docs[1].body);
        }
        let st = rig.status().await;
        assert!(
            st.contains("<pwg:JobState>Completed</pwg:JobState>"),
            "{st}"
        );
        assert_eq!(rig.core.held_pages(), 0, "and nothing is kept");
        rig.stop().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_empty_feeder_ends_the_job() {
    let rig = start("empty").await;
    rig.h.pages(0);
    let job = rig.job(&settings("application/pdf", "RGB24", false)).await;
    assert_eq!(rig.get(&format!("{job}/NextDocument")).await.status, 404);
    let st = rig.status().await;
    assert!(st.contains("<pwg:JobState>Aborted</pwg:JobState>"), "{st}");
    assert!(
        st.contains("<scan:AdfState>ScannerAdfEmpty</scan:AdfState>"),
        "{st}"
    );
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn refuses_bad_settings() {
    let rig = start("refuse").await;
    let flatbed = settings("image/jpeg", "RGB24", false).replace(">Feeder<", ">Platen<");
    assert_eq!(rig.post(&flatbed).await.status, 409);
    let png = settings("image/png", "RGB24", false);
    assert_eq!(rig.post(&png).await.status, 409);
    assert_eq!(rig.post("garbage").await.status, 400);
    let huge = "x".repeat(100 * 1024);
    assert_eq!(rig.post(&huge).await.status, 413);
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn web_pages_cannot_scan() {
    let rig = start("browser").await;
    rig.h.pages(1);
    let port = rig.server.port;
    let xml = settings("image/jpeg", "RGB24", false);
    // a web page's request carries an Origin
    let mut s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let req = format!(
        "POST /eSCL/ScanJobs HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: http://example.com\r\n\
         Connection: close\r\nContent-Length: {}\r\n\r\n{xml}",
        xml.len()
    );
    s.write_all(req.as_bytes()).await.unwrap();
    let mut raw = Vec::new();
    s.read_to_end(&mut raw).await.unwrap();
    assert!(
        raw.starts_with(b"HTTP/1.1 403"),
        "{}",
        String::from_utf8_lossy(&raw)
    );
    // a public name pointed at a local address (DNS rebinding)
    let mut s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    s.write_all(
        b"GET /eSCL/ScannerStatus HTTP/1.1\r\nHost: scan.example.com\r\nConnection: close\r\n\r\n",
    )
    .await
    .unwrap();
    let mut raw = Vec::new();
    s.read_to_end(&mut raw).await.unwrap();
    assert!(
        raw.starts_with(b"HTTP/1.1 403"),
        "{}",
        String::from_utf8_lossy(&raw)
    );
    assert_eq!(rig.h.sheets_fed(), 0);
    rig.stop().await;
}
