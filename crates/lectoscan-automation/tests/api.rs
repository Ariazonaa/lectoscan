//! The local API against the test scanner, over HTTP as a script talks to it: the status, the
//! profiles, a scan that is saved into the profile's folder, the recently saved list, the event
//! stream, and the refusals (no or a wrong token, a web page's request, an unknown profile, a
//! second scan). Every value below is made up.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use lectoscan_app::core::{AppDirs, Core};
use lectoscan_app::i18n::t;
use lectoscan_app::secrets::MemoryStore;
use lectoscan_automation::api::{self, Config, Running};
use lectoscan_automation::hub::Forget;
use lectoscan_automation::{Hub, new_token};
use lectoscan_net::fake::{FakeHandle, FakeScanner};
use serde_json::{Value, json};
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
    let d = std::env::temp_dir().join(format!("lectoscan-api-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

struct Rig {
    core: Arc<Core>,
    hub: Arc<Hub>,
    h: FakeHandle,
    api: Running,
    token: String,
    dir: PathBuf,
}

async fn start(name: &str) -> Rig {
    let dir = temp(name);
    std::fs::write(dir.join("identity.json"), IDENTITY).unwrap();
    std::fs::write(
        dir.join("settings.json"),
        json!({"folder": dir.join("out"), "language": "en"}).to_string(),
    )
    .unwrap();
    let (ep, h) = FakeScanner::start().await;
    let core = Arc::new(
        Core::with_endpoint(AppDirs { base: dir.clone() }, ep)
            .with_secret_store(Arc::new(MemoryStore::default())),
    );
    let hub = Hub::new(core.clone(), Arc::new(Forget));
    hub.follow_history();
    let token = new_token().unwrap();
    let api = api::start(
        hub.clone(),
        &Config {
            bind: IpAddr::V4(Ipv4Addr::LOCALHOST),
            port: 0,
            token: token.clone(),
        },
    )
    .await
    .unwrap();
    Rig {
        core,
        hub,
        h,
        api,
        token,
        dir,
    }
}

impl Rig {
    async fn stop(self) {
        self.api.stop().await;
        self.core.shutdown().await;
        drop(self.h);
        drop(self.hub);
        let _ = std::fs::remove_dir_all(&self.dir);
    }

    fn port(&self) -> u16 {
        self.api.addr.port()
    }

    async fn get(&self, path: &str) -> Reply {
        let auth = format!("Bearer {}", self.token);
        http(self.port(), "GET", path, &[("Authorization", &auth)], "").await
    }

    async fn scan(&self, profile: &str) -> Reply {
        let auth = format!("Bearer {}", self.token);
        let body = json!({ "profile": profile }).to_string();
        http(
            self.port(),
            "POST",
            "/api/v1/scan",
            &[
                ("Authorization", &auth),
                ("Content-Type", "application/json"),
            ],
            &body,
        )
        .await
    }

    fn pdfs(&self) -> Vec<PathBuf> {
        files(&self.dir.join("out"), "pdf")
    }
}

fn files(dir: &Path, ext: &str) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut v: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == ext))
        .collect();
    v.sort();
    v
}

struct Reply {
    status: u16,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body)
            .unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&self.body)))
    }
}

/// One HTTP/1.1 request over a fresh connection, as curl sends it.
async fn http(port: u16, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> Reply {
    let mut s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let mut req =
        format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n");
    for (k, v) in headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    req.push_str(&format!("Content-Length: {}\r\n\r\n{body}", body.len()));
    s.write_all(req.as_bytes()).await.unwrap();
    let mut raw = Vec::new();
    tokio::time::timeout(Duration::from_secs(120), s.read_to_end(&mut raw))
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

#[tokio::test(flavor = "multi_thread")]
async fn without_the_token_or_from_a_web_page_nothing_is_answered() {
    let rig = start("refused").await;
    let port = rig.port();
    for path in ["/api/v1/status", "/api/v1/profiles", "/api/v1/nothing"] {
        let r = http(port, "GET", path, &[], "").await;
        assert_eq!(r.status, 401, "{path}");
        assert_eq!(r.headers["www-authenticate"], "Bearer");
        let wrong = format!("Bearer {}", new_token().unwrap());
        let r = http(port, "GET", path, &[("Authorization", &wrong)], "").await;
        assert_eq!(r.status, 401, "{path}");
    }
    // the right token with one character changed, cut short, or as another scheme
    let mut near = rig.token.clone();
    near.replace_range(63.., "0");
    if near == rig.token {
        near.replace_range(63.., "1");
    }
    for auth in [
        format!("Bearer {near}"),
        format!("Bearer {}", &rig.token[..32]),
        format!("Basic {}", rig.token),
        rig.token.clone(),
    ] {
        let r = http(
            port,
            "GET",
            "/api/v1/status",
            &[("Authorization", &auth)],
            "",
        )
        .await;
        assert_eq!(r.status, 401, "{auth}");
    }
    // a web page's request is refused even with the token
    let auth = format!("Bearer {}", rig.token);
    let r = http(
        port,
        "GET",
        "/api/v1/status",
        &[("Authorization", &auth), ("Origin", "http://evil.example")],
        "",
    )
    .await;
    assert_eq!(r.status, 403);
    let r = http(
        port,
        "POST",
        "/api/v1/scan",
        &[("Origin", "null"), ("Authorization", &auth)],
        "{}",
    )
    .await;
    assert_eq!(r.status, 403);
    assert!(rig.pdfs().is_empty(), "nothing scanned");
    let log = rig.core.log().lines().join("\n");
    assert!(!log.contains(&rig.token), "the token never reaches the log");
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn status_and_profiles() {
    let rig = start("status").await;
    let r = rig.get("/api/v1/status").await;
    assert_eq!(r.status, 200);
    assert_eq!(r.headers["content-type"], "application/json");
    let s = r.json();
    assert_eq!(s["scanning"], false);
    assert_eq!(s["last_scan"], Value::Null);
    assert_eq!(s["profile"], "Document");
    assert!(s["connection"].is_string());
    assert_eq!(s["pages_total"], Value::Null, "not read before a session");
    let r = rig.get("/api/v1/profiles").await;
    assert_eq!(r.status, 200);
    let list = r.json();
    let names: Vec<&str> = list
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        ["Document", "Gray", "Photo", "One-sided", "Automatic"]
    );
    assert_eq!(list[0]["active"], true);
    assert_eq!(list[4]["automatic"], true);
    let auth = format!("Bearer {}", rig.token);
    let r = http(
        rig.port(),
        "DELETE",
        "/api/v1/status",
        &[("Authorization", &auth)],
        "",
    )
    .await;
    assert_eq!(r.status, 405);
    assert_eq!(rig.get("/api/v1/nothing").await.status, 404);
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_scan_is_saved_with_the_profile_asked_for_and_told_as_events() {
    let rig = start("scan").await;
    // the event stream first, so it hears everything
    let mut events = TcpStream::connect(("127.0.0.1", rig.port())).await.unwrap();
    events
        .write_all(
            format!(
                "GET /api/v1/events HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {}\r\n\r\n",
                rig.token
            )
            .as_bytes(),
        )
        .await
        .unwrap();
    let mut seen = Vec::new();
    let mut buf = [0u8; 4096];
    while !String::from_utf8_lossy(&seen).contains(": lectoscan events") {
        let n = tokio::time::timeout(Duration::from_secs(10), events.read(&mut buf))
            .await
            .expect("the stream opens")
            .unwrap();
        assert!(n > 0, "the stream ended");
        seen.extend_from_slice(&buf[..n]);
    }
    assert!(String::from_utf8_lossy(&seen).contains("text/event-stream"));

    rig.h.pages(2);
    // by name, case ignored; the active profile stays
    let r = rig.scan("gray").await;
    assert_eq!(r.status, 200, "{}", String::from_utf8_lossy(&r.body));
    let o = r.json();
    assert_eq!(o["profile"], "Gray");
    assert_eq!(o["pages"], 4);
    assert_eq!(o["error"], Value::Null);
    let docs = o["documents"].as_array().unwrap();
    assert_eq!(docs.len(), 1);
    let file = PathBuf::from(docs[0]["file"].as_str().unwrap());
    assert!(file.is_file(), "{}", file.display());
    assert_eq!(rig.pdfs(), std::slice::from_ref(&file));
    assert_eq!(rig.core.settings().active().unwrap().name, "Document");
    assert_eq!(rig.core.held_pages(), 0, "the pages are let go");

    // the event stream told it all, in order
    let mut text = String::from_utf8_lossy(&seen).into_owned();
    while !text.contains("event: scan_finished") {
        let n = tokio::time::timeout(Duration::from_secs(30), events.read(&mut buf))
            .await
            .expect("the events come")
            .unwrap();
        assert!(n > 0, "the stream ended");
        text.push_str(&String::from_utf8_lossy(&buf[..n]));
    }
    let started = text.find("event: scan_started").expect("started");
    let page = text.find("event: page").expect("page");
    let saved = text.find("event: saved").expect("saved");
    let finished = text.find("event: scan_finished").unwrap();
    assert!(started < page && page < saved && saved < finished, "{text}");
    assert!(text.contains(r#""source":"api""#), "{text}");
    assert!(text.contains(r#""profile":"Gray""#), "{text}");
    let name = file.file_name().unwrap().to_string_lossy().into_owned();
    assert!(text.contains(&format!(r#""name":"{name}""#)), "{text}");

    // the status and the recently saved list know it
    let s = rig.get("/api/v1/status").await.json();
    assert_eq!(s["last_scan"]["name"], name.as_str());
    assert_eq!(s["last_scan"]["pages"], 4);
    assert_eq!(s["last_scan"]["profile"], "Gray");
    // read again after the scan: the test scanner's 1234 and the two sheets
    assert_eq!(s["pages_total"], 1236);
    let recent = rig.get("/api/v1/recent").await.json();
    assert_eq!(recent[0]["name"], name.as_str());
    assert_eq!(recent[0]["missing"], false);
    drop(events);
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn unknown_profiles_an_empty_feeder_and_a_second_scan_are_refused() {
    let rig = start("refusals").await;
    let r = rig.scan("Nope").await;
    assert_eq!(r.status, 404);
    assert!(r.json()["error"].is_string());
    let auth = format!("Bearer {}", rig.token);
    let r = http(
        rig.port(),
        "POST",
        "/api/v1/scan",
        &[("Authorization", &auth)],
        "{\"profil\": \"x\"}",
    )
    .await;
    assert_eq!(r.status, 400, "a typo is no scan with the active profile");

    // nothing in the feeder: nothing saved, the reason told
    rig.h.pages(0);
    let r = rig.scan("").await;
    assert_eq!(r.status, 503, "{}", String::from_utf8_lossy(&r.body));
    let o = r.json();
    assert_eq!(o["profile"], "Document", "empty: the active profile");
    assert!(o["error"].as_str().is_some_and(|e| !e.is_empty()));
    assert!(o["documents"].as_array().unwrap().is_empty());

    // a slow scan; a second request meanwhile is refused
    rig.h.pages(3);
    rig.h.feed_delay(Duration::from_millis(400));
    let first = {
        let port = rig.port();
        let auth = auth.clone();
        tokio::spawn(async move {
            http(
                port,
                "POST",
                "/api/v1/scan",
                &[("Authorization", &auth)],
                "{\"profile\": \"Document\"}",
            )
            .await
        })
    };
    for _ in 0..100 {
        if rig.core.is_scanning() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(rig.core.is_scanning());
    let r = rig.scan("Photo").await;
    assert_eq!(r.status, 409);
    assert_eq!(first.await.unwrap().status, 200);
    assert_eq!(rig.pdfs().len(), 1);
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_finished_pdf_comes_back_searchable() {
    let rig = start("api-ocr").await;
    let auth = format!("Bearer {}", rig.token);
    let ask = |path: &'static str, body: &'static str| {
        let auth = auth.clone();
        let port = rig.port();
        async move { http(port, "POST", path, &[("Authorization", &auth)], body).await }
    };
    let r = ask("/api/v1/ocr", "no pdf").await;
    assert_eq!(
        (r.status, &r.json()["error"]),
        (422, &json!("not a PDF file"))
    );
    assert_eq!(ask("/api/v1/ocr?lang=deu", "x").await.status, 400);
    assert_eq!(ask("/api/v1/ocr?language=-x%20", "x").await.status, 400);
    assert_eq!(rig.get("/api/v1/ocr").await.status, 405);
    let r = http(rig.port(), "POST", "/api/v1/ocr", &[], "%PDF-").await;
    assert_eq!(r.status, 401);

    // a page without a picture: nothing to read, the file comes back as it was
    let page = "%PDF-1.4\n1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n2 0 obj\n<< /Type \
                /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n3 0 obj\n<< /Type /Page /Parent 2 0 R \
                /MediaBox [0 0 100 100] >>\nendobj\nxref\n0 4\n0000000000 65535 f \n0000000009 \
                00000 n \n0000000058 00000 n \n0000000115 00000 n \ntrailer\n<< /Size 4 /Root 1 0 \
                R >>\nstartxref\n186\n%%EOF\n";
    let r = ask("/api/v1/ocr", page).await;
    assert_eq!((r.status, r.body.as_slice()), (200, page.as_bytes()));
    assert_eq!(r.headers["lectoscan-pages-read"], "0");
    rig.stop().await;
}

/// A PDF whose pages keep a reader busy: each draws the same long form again and again.
fn busy_pdf(pages: usize) -> String {
    let content = "/F Do ".repeat(3000);
    let form = " ".repeat(5000);
    let kids: String = (0..pages).map(|n| format!("{} 0 R ", n + 5)).collect();
    let mut objects = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
        format!("<< /Type /Pages /Kids [{kids}] /Count {pages} /MediaBox [0 0 100 100] >>"),
        format!(
            "<< /Length {} >>\nstream\n{content}\nendstream",
            content.len()
        ),
        format!(
            "<< /Subtype /Form /Length {} >>\nstream\n{form}\nendstream",
            form.len()
        ),
    ];
    let page = "<< /Type /Page /Contents 3 0 R /Resources << /XObject << /F 4 0 R >> >> >>";
    objects.extend((0..pages).map(|_| page.to_owned()));
    let mut out = "%PDF-1.4\n".to_owned();
    let mut table = String::new();
    for (i, o) in objects.iter().enumerate() {
        table += &format!("{:010} 00000 n \n", out.len());
        out += &format!("{} 0 obj\n{o}\nendobj\n", i + 1);
    }
    let (at, size) = (out.len(), objects.len() + 1);
    out + &format!(
        "xref\n0 {size}\n0000000000 65535 f \n{table}trailer\n<< /Size {size} /Root 1 0 R >>\n\
         startxref\n{at}\n%%EOF\n"
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn a_client_that_hangs_up_stops_its_pdf() {
    let rig = start("api-hang-up").await;
    let auth = format!("Bearer {}", rig.token);
    let port = rig.port();
    let head = [("Authorization", auth.as_str())];
    let took = |started: std::time::Instant| started.elapsed();
    let started = std::time::Instant::now();
    let r = http(port, "POST", "/api/v1/ocr", &head, &busy_pdf(4)).await;
    assert_eq!(r.status, 200);
    let four = took(started);

    let many = busy_pdf(60);
    let gone = http(port, "POST", "/api/v1/ocr", &head, &many);
    let _ = tokio::time::timeout(four / 2, gone).await;
    let started = std::time::Instant::now();
    let r = http(port, "POST", "/api/v1/ocr", &head, "no pdf").await;
    assert_eq!(r.status, 422);
    assert!(
        took(started) < four * 3,
        "{:?}, four pages took {four:?}",
        took(started)
    );
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cancelled_scan_answers_and_ends_without_a_failure() {
    let rig = start("cancel").await;
    let mut events = rig.hub.subscribe();
    let scan = async |pages: u32| {
        let ((), r) = tokio::join!(
            async {
                while rig.hub.can_cancel().is_none() || rig.h.sheets_fed() < pages {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
                let id = rig.hub.can_cancel().unwrap().id;
                assert!(rig.hub.cancel(id));
            },
            rig.scan("")
        );
        // as for every scan that brought nothing
        assert_eq!(r.status, if pages == 0 { 503 } else { 200 });
        r.json()
    };
    // no page yet, not even connected
    rig.h.pages(4);
    rig.h.stall_control(0x11);
    let o = scan(0).await;
    assert_eq!((&o["pages"], &o["documents"]), (&json!(0), &json!([])));
    assert_eq!(o["error"], t("scan.cancelled"));
    let mut told = Vec::new();
    while let Ok(e) = events.try_recv() {
        told.push(e.name());
    }
    assert_eq!(told, ["scan_started", "scan_finished"]);
    let s = rig.get("/api/v1/status").await.json();
    assert_eq!(s["scanning"], false);
    assert!(rig.hub.can_cancel().is_none() && !rig.hub.is_scanning());

    // with pages it is a scan that stopped early: they are saved
    rig.h.stall_control(0);
    rig.h.feed_delay(Duration::from_millis(300));
    let o = scan(2).await;
    let sheets = rig.h.sheets_fed();
    assert!((2..4).contains(&sheets), "{sheets}");
    assert_eq!(o["pages"], 2 * sheets);
    assert_eq!(o["error"], t("scan.cancelled_kept"));
    assert_eq!(o["documents"].as_array().unwrap().len(), 1);
    assert_eq!(rig.pdfs().len(), 1);
    assert_eq!(rig.core.held_pages(), 0);
    assert!(rig.hub.can_cancel().is_none() && !rig.hub.is_scanning());
    rig.stop().await;
}

/// The iX100 waits for another sheet: what runs can be finished then, and it is told as one scan
/// that went well.
#[tokio::test(flavor = "multi_thread")]
async fn a_scan_finished_between_two_sheets_is_told_once() {
    let rig = start("finish").await;
    rig.h.model(lectoscan_net::fake::FakeModel::Ix100);
    let mut events = rig.hub.subscribe();
    rig.h.pages(1);
    // long enough to be seen while it is fed
    rig.h.feed_delay(Duration::from_millis(300));
    let between = async |waits: bool| {
        let limit = std::time::Instant::now() + Duration::from_secs(20);
        while rig.hub.can_cancel().is_some_and(|c| c.finish) != waits {
            assert!(
                std::time::Instant::now() < limit,
                "never: between two sheets {waits}"
            );
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    let ((), r) = tokio::join!(
        async {
            between(true).await;
            rig.h.pages(1);
            between(false).await;
            between(true).await;
            assert!(rig.hub.cancel(rig.hub.can_cancel().unwrap().id));
        },
        rig.scan("")
    );
    let o = r.json();
    assert_eq!((&o["pages"], &o["error"]), (&json!(2), &json!(null)), "{o}");
    let mut told = Vec::new();
    while let Ok(e) = events.try_recv() {
        told.push(e.name());
    }
    let count = |n: &str| told.iter().filter(|t| **t == n).count();
    assert_eq!((count("scan_started"), count("scan_failed")), (1, 0));
    rig.stop().await;
}
