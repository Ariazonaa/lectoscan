//! The web interface against the test scanner, over HTTP as a browser talks to it: the first
//! opening, pairing, a scan with its preview and download, profiles, settings, and everything
//! that is refused. Every value below is made up.

use std::net::{IpAddr, Ipv4Addr};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use lectoscan_app::core::{AppDirs, Core, NewSecrets};
use lectoscan_app::i18n::{Lang, t};
use lectoscan_app::profiles::{SaveTarget, Split};
use lectoscan_automation::Hub;
use lectoscan_net::fake::{FakeHandle, FakeScanner};
use lectoscan_service::config;
use lectoscan_service::service::{self, Fallback, Options};
use lectoscan_service::web::{self, Config, Host, Running, SwitchFuture, Switches};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::watch;
use tokio::task::JoinHandle;

const PASSWORD: &str = "made-up-word";

const IDENTITY: &str = r#"{
  "host_id": "1122334455667788",
  "host_mac": "020000000001",
  "host_port": 55265,
  "json_calls": [
    {"sub": "0x0410", "request": {"current_user_id": "user-1"}},
    {"sub": "0x0610", "request": {"prof_id": "prof-1"}}
  ]
}"#;

struct Parts(Mutex<(String, bool)>);

impl Host for Parts {
    fn switches(&self) -> Switches {
        let s = self.0.lock().unwrap();
        Switches {
            ocr: s.0.clone(),
            ocr_fixed: false,
            airscan: s.1,
            airscan_fixed: false,
        }
    }

    fn switch<'a>(&'a self, ocr: &'a str, airscan: bool) -> SwitchFuture<'a> {
        *self.0.lock().unwrap() = (ocr.to_owned(), airscan);
        Box::pin(async { Ok(()) })
    }
}

struct Rig {
    dir: PathBuf,
    core: Arc<Core>,
    h: FakeHandle,
    web: Running,
    stop: watch::Sender<bool>,
    service: JoinHandle<()>,
    cookie: String,
}

struct Reply {
    status: u16,
    head: String,
    body: Vec<u8>,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body)
            .unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&self.body)))
    }

    fn header(&self, name: &str) -> Option<&str> {
        self.head.lines().find_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.eq_ignore_ascii_case(name).then(|| v.trim())
        })
    }
}

/// A new service nobody has set up: no pairing, no settings but the first ones.
async fn start(name: &str) -> Rig {
    start_with(name, web::REVIEW_WAIT).await
}

async fn start_with(name: &str, wait: Duration) -> Rig {
    start_in(empty(name), wait).await
}

fn empty(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("lectoscan-web-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

async fn start_in(dir: PathBuf, wait: Duration) -> Rig {
    start_core(dir, wait, |core| core).await
}

async fn start_core(dir: PathBuf, wait: Duration, more: impl FnOnce(Core) -> Core) -> Rig {
    let scans = dir.join("scans");
    let mut s = config::first_settings(&scans, Lang::En);
    for p in &mut s.profiles {
        p.ocr = false;
        p.auto_rotate = false;
        p.drop_blank = false;
        p.name_pattern = "Scan {nr}".into();
    }
    s.save(&dir).unwrap();
    let (ep, h) = FakeScanner::start().await;
    let core = Core::with_endpoint(AppDirs { base: dir.clone() }, ep)
        .with_secret_store(config::new_store())
        .with_rescue();
    let core = Arc::new(more(core));
    let fallback = Fallback {
        folder: config::fallback_folder(&dir),
    };
    let hub = Hub::new(core.clone(), Arc::new(fallback));
    hub.follow_history();
    let cfg = Config {
        bind: Some(IpAddr::V4(Ipv4Addr::LOCALHOST)),
        port: 0,
        any_source: false,
        scans,
        secrets: dir.join(config::SECRETS),
        ip_fixed: true,
        review_wait: wait,
    };
    let parts = Arc::new(Parts(Mutex::new(("auto".into(), true))));
    let web = web::start(hub.clone(), parts, &dir, cfg).await.unwrap();
    let (stop, rx) = watch::channel(false);
    let opts = Options {
        retry: Duration::from_millis(100),
        poll: Duration::from_millis(50),
    };
    let service = tokio::spawn(async move { service::run(&hub, rx, &opts).await });
    Rig {
        dir,
        core,
        h,
        web,
        stop,
        service,
        cookie: String::new(),
    }
}

impl Rig {
    async fn send(&self, method: &str, path: &str, extra: &str, body: &str) -> Reply {
        let port = self.web.port;
        let mut s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let req = format!(
            "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\
             Cookie: {}\r\n{extra}Content-Length: {}\r\n\r\n{body}",
            self.cookie,
            body.len()
        );
        s.write_all(req.as_bytes()).await.unwrap();
        let mut all = Vec::new();
        s.read_to_end(&mut all).await.unwrap();
        let end = all.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        let head = String::from_utf8(all[..end].to_vec()).unwrap();
        Reply {
            status: head[9..12].parse().unwrap(),
            head,
            body: all[end + 4..].to_vec(),
        }
    }

    async fn get(&self, path: &str) -> Reply {
        self.send("GET", path, "", "").await
    }

    /// As the page does it, with its origin.
    async fn post(&self, path: &str, body: &Value) -> Reply {
        let origin = format!("Origin: http://127.0.0.1:{}\r\n", self.web.port);
        self.send("POST", path, &origin, &body.to_string()).await
    }

    async fn sign_in(&mut self) {
        let body = json!({"code": self.web.code().unwrap(), "password": PASSWORD});
        let r = self.post("/api/setup", &body).await;
        assert_eq!(r.status, 200, "{}", r.head);
        let c = r.header("set-cookie").unwrap();
        assert!(c.contains("HttpOnly") && c.contains("SameSite=Strict"));
        self.cookie = c.split(';').next().unwrap().to_owned();
    }

    /// Waits until the state is as `ok` says.
    async fn until(&self, what: &str, ok: impl Fn(&Value) -> bool) -> Value {
        let mut last = Value::Null;
        // two minutes: a busy Mac on GitHub takes long for the pages
        for _ in 0..2400 {
            last = self.get("/api/state").await.json();
            if ok(&last) {
                return last;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("{what}: {last}");
    }

    async fn pair(&self) {
        let r = self.post("/api/pair", &json!({})).await;
        assert_eq!(r.status, 200, "{}", String::from_utf8_lossy(&r.body));
        let id = lectoscan_net::Identity::load(self.dir.join("identity.json")).unwrap();
        // the user taps Lectoscan on the scanner
        self.h.set_selected(&id.host_id_hex());
        self.until("connected", |s| s["connected"] == true).await;
    }

    async fn stop(self) {
        self.web.stop().await;
        let _ = self.stop.send(true);
        self.service.await.unwrap();
        drop(self.core);
        drop(self.h);
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_service_is_set_up_and_scans_from_the_browser() {
    let mut rig = start("scan").await;
    let s = rig.get("/api/start").await.json();
    assert_eq!(s["state"], "setup");
    rig.sign_in().await;
    assert_eq!(rig.get("/api/start").await.json()["state"], "in");
    let p = rig.get("/api/pair").await.json();
    assert_eq!((&p["paired"], &p["kind"]), (&json!(false), &json!("panel")));
    rig.pair().await;

    let all = rig.get("/api/profiles").await.json();
    let first = &all["profiles"][0];
    assert_eq!(first["folder"], first["name"]);
    // a sheet with a dark block, so there is something to see
    let sheet = image::RgbImage::from_fn(1240, 1754, |x, y| {
        let ink = (200..900).contains(&x) && (300..1200).contains(&y) && y % 40 < 18;
        image::Rgb(if ink { [20; 3] } else { [250; 3] })
    });
    let jpeg = lectoscan_doc::page::encode_rgb(&sheet, 90).unwrap();
    rig.h.images(vec![jpeg], 1240, 1754);
    rig.h.pages(2);
    let r = rig
        .post("/api/scan", &json!({"profile": first["id"]}))
        .await;
    assert_eq!(r.status, 200);
    let s = rig
        .until("scanned", |s| {
            s["live"]["ended"] == 1 && s["live"]["running"] == false
        })
        .await;
    assert_eq!(s["live"]["error"], Value::Null, "{s}");
    let docs = rig.get("/api/documents").await.json();
    let d = &docs[0];
    assert_eq!((&d["id"], &d["files"]), (&s["last"], &json!(1)), "{docs}");
    let pages = d["pages"].as_u64().unwrap();
    assert!(pages >= 2);

    // every page has a preview, there is none after the last
    let base = format!("/api/documents/{}", d["id"]);
    for n in 1..=pages {
        let r = rig.get(&format!("{base}/page/{n}")).await;
        assert_eq!(
            (r.status, r.header("content-type")),
            (200, Some("image/jpeg"))
        );
        assert!(r.body.starts_with(&[0xff, 0xd8]));
    }
    assert_eq!(
        rig.get(&format!("{base}/page/{}", pages + 1)).await.status,
        404
    );
    let r = rig.get(&format!("{base}/file/1")).await;
    assert_eq!(r.header("content-type"), Some("application/pdf"));
    assert!(
        r.header("content-disposition")
            .unwrap()
            .starts_with("attachment")
    );
    assert!(r.body.starts_with(b"%PDF"));
    for bad in [
        "/file/0",
        "/file/2",
        "/file/x",
        "/file/../../settings.json",
        "",
    ] {
        assert_eq!(rig.get(&format!("{base}{bad}")).await.status, 404, "{bad}");
    }
    let r = rig.post("/api/scan", &json!({"profile": "none"})).await;
    assert_eq!(r.status, 404);
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_told_or_changed_without_signing_in() {
    let mut rig = start("refused").await;
    let page = rig.get("/").await;
    assert_eq!(page.status, 200);
    let csp = page.header("content-security-policy").unwrap();
    assert!(csp.contains("default-src 'none'") && csp.contains("frame-ancestors 'none'"));
    let paths = [
        ("GET", "/api/state"),
        ("GET", "/api/documents"),
        ("GET", "/api/documents/1/file/1"),
        ("GET", "/api/profiles"),
        ("GET", "/api/settings"),
        ("GET", "/api/log"),
        ("GET", "/api/diagnostics"),
        ("GET", "/api/pair"),
        ("POST", "/api/pair"),
        ("POST", "/api/scan"),
        ("GET", "/api/draft"),
        ("POST", "/api/draft"),
        ("DELETE", "/api/draft"),
        ("POST", "/api/draft/save"),
        ("GET", "/api/draft/page/1"),
        ("POST", "/api/check"),
        ("POST", "/api/profiles"),
        ("DELETE", "/api/profiles/x"),
        ("POST", "/api/settings"),
        ("POST", "/api/password"),
        ("POST", "/api/connect"),
        ("GET", "/api/others"),
        ("POST", "/api/others"),
        ("POST", "/api/others/search"),
    ];
    for (m, p) in paths {
        assert_eq!(rig.send(m, p, "", "{}").await.status, 401, "{m} {p}");
    }
    let code = rig.web.code().unwrap();
    let body = json!({"code": code, "password": PASSWORD}).to_string();
    let other = "Origin: http://site.example\r\n";
    assert_eq!(
        rig.send("POST", "/api/setup", other, &body).await.status,
        403
    );
    rig.sign_in().await;
    assert!(rig.web.code().is_none());
    // signed in, but the request comes from another page
    let r = rig.send("POST", "/api/scan", other, "{}").await;
    assert_eq!(r.status, 403);
    let r = rig.send("DELETE", "/api/profiles/x", other, "").await;
    assert_eq!(r.status, 403);
    // the code is used up, the password works, a wrong one does not
    let r = rig.send("POST", "/api/setup", "", &body).await;
    assert_eq!(r.status, 403);
    let r = rig.post("/api/login", &json!({"password": "wrong"})).await;
    assert_eq!(r.status, 403);
    let r = rig.post("/api/login", &json!({"password": PASSWORD})).await;
    assert_eq!(r.status, 200);
    let log = rig.get("/api/log").await.json().to_string();
    assert!(!log.contains(PASSWORD) && !log.contains(&code));
    assert_eq!(rig.post("/api/logout", &json!({})).await.status, 200);
    assert_eq!(rig.get("/api/state").await.status, 401);
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn profiles_and_settings_are_changed_in_the_browser() {
    let mut rig = start("change").await;
    rig.sign_in().await;
    let all = rig.get("/api/profiles").await.json();
    let count = all["profiles"].as_array().unwrap().len();
    let mut form = json!({
        "id": "", "name": "Post", "dpi": 200, "color": "gray", "duplex": false, "format": "pdf",
        "folder": "Post/2026", "pattern": "{date} {nr}", "ocr": true, "drop_blank": true,
        "auto_rotate": true, "clean": false, "split": "content", "split_pages": 2,
    });
    let r = rig.post("/api/profiles", &json!({"profile": form})).await;
    assert_eq!(r.status, 200, "{}", String::from_utf8_lossy(&r.body));
    let list = r.json()["profiles"].as_array().unwrap().clone();
    assert_eq!(list.len(), count + 1);
    let new = list.last().unwrap();
    assert_eq!(
        (&new["name"], &new["folder"]),
        (&json!("Post"), &json!("Post/2026"))
    );
    let id = new["id"].as_str().unwrap().to_owned();
    let saved = rig.core.settings();
    let p = saved.profiles.iter().find(|p| p.id == id).unwrap();
    assert_eq!(p.folder, rig.dir.join("scans").join("Post").join("2026"));
    assert_eq!(p.target_folders(), [p.folder.as_path()]);
    assert_eq!(p.split, Split::Content);

    form["id"] = json!(id);
    for (key, bad) in [
        ("folder", json!("../../etc")),
        ("name", json!(" ")),
        ("dpi", json!(1200)),
    ] {
        let mut f = form.clone();
        f[key] = bad;
        assert_eq!(
            rig.post("/api/profiles", &json!({"profile": f}))
                .await
                .status,
            422,
            "{key}"
        );
    }
    // An imported desktop setting has no field here, even when it needs correcting.
    let mut s = saved;
    let p = s.profiles.iter_mut().find(|p| p.id == id).unwrap();
    p.after_save = lectoscan_app::after_save::AfterSave::Email;
    p.email_to = "bad address".into();
    rig.core.set_settings(s).unwrap();
    form["name"] = json!("Briefe");
    assert_eq!(
        rig.post("/api/profiles", &json!({"profile": form}))
            .await
            .status,
        200
    );
    let origin = format!("Origin: http://127.0.0.1:{}\r\n", rig.web.port);
    let s = rig.core.settings();
    let p = s.profiles.iter().find(|p| p.id == id).unwrap();
    assert_eq!(p.email_to, "bad address");
    assert_eq!(p.name, "Briefe");
    let path = format!("/api/profiles/{id}");
    assert_eq!(rig.send("DELETE", &path, &origin, "").await.status, 200);
    assert_eq!(rig.core.settings().profiles.len(), count);

    let mut set = json!({"ip": "", "use_scanner": "", "language": "en", "ocr": "tesseract", "airscan": false});
    let r = rig.post("/api/settings", &set).await.json();
    assert_eq!(r["switches"]["ocr"], "tesseract");
    assert_eq!(r["switches"]["airscan"], false);
    set["ip"] = json!("no address");
    assert_eq!(rig.post("/api/settings", &set).await.status, 422);
    rig.stop().await;
}

/// A network scanner of another maker: our own AirScan server with a simulated one behind it.
#[tokio::test(flavor = "multi_thread")]
async fn another_makers_scanner_is_chosen_by_its_address() {
    let dir = empty("printer");
    std::fs::write(
        dir.join("identity.json"),
        r#"{"host_id":"1122334455667788","host_mac":"020000000001","host_port":0,"json_calls":
        [{"sub":"0x0410","request":{"current_user_id":"user-1"}},{"sub":"0x0610","request":{"prof_id":"prof-1"}}]}"#,
    )
    .unwrap();
    let (ep, h) = FakeScanner::start().await;
    let printer = Arc::new(
        Core::with_endpoint(AppDirs { base: dir.clone() }, ep)
            .with_secret_store(config::new_store()),
    );
    printer.connect().await;
    let cfg = lectoscan_escl::Config {
        bind: Some(IpAddr::V4(Ipv4Addr::LOCALHOST)),
        port: Some(0),
        announce: false,
        ..lectoscan_escl::Config::default()
    };
    let escl = lectoscan_escl::start(printer.clone(), &dir, &cfg).await;
    let escl = escl.unwrap();

    let mut rig = start("others").await;
    rig.sign_in().await;
    let o = rig.get("/api/others").await.json();
    assert_eq!((&o["chosen"], &o["list"]), (&json!(""), &json!([])));
    for bad in ["printer.local", "8.8.8.8", "http://example.com/eSCL"] {
        let r = rig
            .post("/api/others/search", &json!({"address": bad}))
            .await;
        assert_eq!(r.status, 422, "{bad}");
    }
    // only what was found can be chosen
    let made_up = json!({"name": "lectoscan-escl:http://10.0.0.7:80/eSCL#", "paper": "a4"});
    assert_eq!(rig.post("/api/others", &made_up).await.status, 422);

    let at = json!({"address": format!("127.0.0.1:{}", escl.port)});
    let o = rig.post("/api/others/search", &at).await.json();
    let name = o["list"][0]["name"].clone();
    assert!(o["list"][0]["label"].as_str().unwrap().contains("ScanSnap"));
    let o = rig
        .post("/api/others", &json!({"name": name, "paper": "letter"}))
        .await
        .json();
    assert_eq!((&o["chosen"], &o["paper"]), (&name, &json!("letter")));
    assert_eq!(
        rig.post("/api/connect", &json!({})).await.json()["ok"],
        true
    );
    assert!(rig.get("/api/settings").await.json()["other"].is_string());

    let page = |level: u8| {
        let img = image::GrayImage::from_fn(2480, 3508, |x, y| {
            let print = (300..2200).contains(&x) && (400..3000).contains(&y) && (y / 24) % 4 == 0;
            image::Luma([if print { level } else { 250 }])
        });
        let mut out = Vec::new();
        image::codecs::jpeg::JpegEncoder::new(&mut out)
            .encode_image(&img)
            .unwrap();
        out
    };
    h.images(vec![page(10), page(60)], 2480, 3508);
    h.pages(1);
    let r = rig.core.scan(lectoscan_net::Trigger::Pc).await;
    assert_eq!((r.error, r.pages.len()), (None, 2));

    // and the ScanSnap again
    let back = json!({"name": "", "paper": "letter"});
    let o = rig.post("/api/others", &back).await.json();
    assert_eq!(o["chosen"], "");
    assert!(rig.core.sane().is_none());
    rig.stop().await;
    escl.stop().await;
    printer.shutdown().await;
    let _ = std::fs::remove_dir_all(&dir);
}

/// Pages laid on a glass one by one wait for each other, also when nobody asked to look first.
#[tokio::test(flavor = "multi_thread")]
async fn pages_from_the_glass_wait_for_the_next_one() {
    let page = |level: u8| {
        let img = image::GrayImage::from_fn(1240, 1754, |x, y| {
            let print = (150..1100).contains(&x) && (200..1500).contains(&y) && (y / 12) % 4 == 0;
            image::Luma([if print { level } else { 250 }])
        });
        let mut out = Vec::new();
        image::codecs::jpeg::JpegEncoder::new(&mut out)
            .encode_image(&img)
            .unwrap();
        out
    };
    let printer = lectoscan_airscan::fake::Printer::start(lectoscan_airscan::fake::State {
        pages: [10, 60, 110].map(page).into(),
        ..Default::default()
    })
    .await;
    let mut rig = start("glass").await;
    rig.sign_in().await;
    let at = json!({"address": printer.address()});
    let o = rig.post("/api/others/search", &at).await.json();
    let choice = json!({"name": o["list"][0]["name"], "paper": "a4"});
    assert_eq!(rig.post("/api/others", &choice).await.status, 200);
    assert_eq!(
        rig.post("/api/connect", &json!({})).await.json()["ok"],
        true
    );
    let profile = rig.core.settings().profile;
    let pages = async |rig: &Rig, n: usize| {
        // as in `until`: a busy computer takes long for the pages
        for _ in 0..2400 {
            let d = rig.get("/api/draft").await;
            if d.status == 200 && d.json()["leaves"].as_array().is_some_and(|l| l.len() == n) {
                return d.json();
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("no draft with {n} pages");
    };
    // the first one without asking to look at it, the others as the page adds them
    for n in 1..=3 {
        let scan = json!({"profile": profile, "review": n > 1});
        for _ in 0..2400 {
            if rig.post("/api/scan", &scan).await.status == 200 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        pages(&rig, n).await;
        assert_eq!(rig.get("/api/state").await.json()["glass"], true);
    }
    assert_eq!(rig.get("/api/documents").await.json(), json!([]));
    let version = pages(&rig, 3).await["version"].clone();
    let save = json!({"name": "", "version": version});
    for _ in 0..100 {
        if rig.post("/api/draft/save", &save).await.status == 200 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    for _ in 0..200 {
        let d = rig.get("/api/documents").await.json();
        if d.as_array().is_some_and(|d| !d.is_empty()) {
            assert_eq!(
                (d.as_array().unwrap().len(), &d[0]["pages"]),
                (1, &json!(3))
            );
            rig.stop().await;
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("nothing saved");
}

/// A feeder for one side: the fronts wait for their backs, which are sorted in.
#[tokio::test(flavor = "multi_thread")]
async fn backs_are_sorted_in_behind_their_fronts() {
    let page = |level: u8| {
        let img = image::GrayImage::from_fn(1240, 1754, |x, y| {
            let print = (150..1100).contains(&x) && (200..1500).contains(&y) && (y / 12) % 4 == 0;
            image::Luma([if print { level } else { 250 }])
        });
        let mut out = Vec::new();
        image::codecs::jpeg::JpegEncoder::new(&mut out)
            .encode_image(&img)
            .unwrap();
        out
    };
    let printer = lectoscan_airscan::fake::Printer::start(lectoscan_airscan::fake::State {
        feeder: Some("ScannerAdfLoaded"),
        pages: [10, 60, 110].map(page).into(),
        ..Default::default()
    })
    .await;
    let mut rig = start("backs").await;
    rig.sign_in().await;
    let at = json!({"address": printer.address()});
    let o = rig.post("/api/others/search", &at).await.json();
    let choice = json!({"name": o["list"][0]["name"], "paper": "a4"});
    assert_eq!(rig.post("/api/others", &choice).await.status, 200);
    assert_eq!(
        rig.post("/api/connect", &json!({})).await.json()["ok"],
        true
    );
    let profile = rig.core.settings().profile;
    let pages = async |rig: &Rig, n: usize| {
        // as in `until`: a busy computer takes long for the pages
        for _ in 0..2400 {
            let d = rig.get("/api/draft").await;
            if d.status == 200 && d.json()["leaves"].as_array().is_some_and(|l| l.len() == n) {
                return d.json();
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("no draft with {n} pages");
    };
    let scan = async |rig: &Rig, backs: bool| {
        let scan = json!({"profile": profile, "review": backs, "backs": backs});
        for _ in 0..2400 {
            if rig.post("/api/scan", &scan).await.status == 200 {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("no scan");
    };
    let ids = |d: &Value| -> Vec<u64> {
        let leaves = d["leaves"].as_array().unwrap();
        leaves.iter().map(|l| l["id"].as_u64().unwrap()).collect()
    };
    scan(&rig, false).await;
    let fronts = ids(&pages(&rig, 3).await);
    assert_eq!(rig.get("/api/state").await.json()["one_side"], true);
    printer.state().pages = [111, 61, 11].map(page).into();
    scan(&rig, true).await;
    let mut all = ids(&pages(&rig, 6).await);
    for _ in 0..100 {
        if all[1] > fronts[2] {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
        all = ids(&pages(&rig, 6).await);
    }
    // the ids count up in the order they were scanned
    let n = fronts[0];
    assert_eq!(all, [n, n + 5, n + 1, n + 4, n + 2, n + 3]);
    // whole sheets now: the next stack's fronts have no backs yet, these have
    assert_eq!(rig.get("/api/state").await.json()["one_side"], false);

    // one back too few: at the end, and it is said
    printer.state().pages = [10, 60].map(page).into();
    scan(&rig, true).await;
    pages(&rig, 8).await;
    printer.state().pages = [11].map(page).into();
    scan(&rig, true).await;
    let end = ids(&pages(&rig, 9).await);
    assert_eq!(end[..6], all[..]);
    let live = rig.get("/api/state").await.json()["live"]["error"].clone();
    assert!(
        live.as_str()
            .is_some_and(|e| e.contains('2') && e.contains('1')),
        "{live}"
    );
    rig.stop().await;
}

/// The order chosen in the browser survives a crash: the pages are saved like that at the next
/// start, as one document.
#[tokio::test(flavor = "multi_thread")]
async fn a_draft_is_saved_as_it_was_after_a_crash() {
    let mut rig = start("draft-crash").await;
    rig.sign_in().await;
    rig.pair().await;
    review(&rig).await;
    let d = review(&rig).await;
    let mut leaves = d["leaves"].as_array().unwrap().clone();
    leaves.reverse();
    leaves[1]["keep"] = json!(false);
    assert_eq!(rig.post("/api/draft", &json!(leaves)).await.status, 200);
    // the disk as a power cut leaves it
    let dir = empty("draft-crashed");
    let from = rig.dir.join(lectoscan_app::rescue::DIR);
    for run in std::fs::read_dir(from).unwrap() {
        let run = run.unwrap();
        let to = dir.join(lectoscan_app::rescue::DIR).join(run.file_name());
        std::fs::create_dir_all(&to).unwrap();
        for f in std::fs::read_dir(run.path()).unwrap() {
            let f = f.unwrap();
            if f.file_name() != "lock" {
                std::fs::copy(f.path(), to.join(f.file_name())).unwrap();
            }
        }
    }
    rig.stop().await;

    let mut rig = start_in(dir, web::REVIEW_WAIT).await;
    rig.sign_in().await;
    rig.until("saved", |s| s["rescued"]["saved"] == leaves.len())
        .await;
    let docs = rig.get("/api/documents").await.json();
    assert_eq!(docs.as_array().unwrap().len(), 1, "{docs}");
    assert_eq!(docs[0]["pages"], json!(leaves.len() - 1));
    let r = rig.get("/api/diagnostics").await;
    let text = String::from_utf8(r.body.clone()).unwrap();
    assert_eq!(r.status, 200);
    assert!(text.starts_with("Lectoscan diagnostics"), "{text}");
    assert!(r.header("content-disposition").unwrap().contains(".txt"));
    rig.stop().await;
}

/// Two sheets scanned to be looked at first; the sides in the draft.
async fn review(rig: &Rig) -> Value {
    let sheet = image::RgbImage::from_fn(1240, 1754, |x, y| {
        image::Rgb(if x > 300 && y % 40 < 18 {
            [20; 3]
        } else {
            [250; 3]
        })
    });
    let jpeg = lectoscan_doc::page::encode_rgb(&sheet, 90).unwrap();
    rig.h.images(vec![jpeg], 1240, 1754);
    rig.h.pages(2);
    let all = rig.get("/api/profiles").await.json();
    let before = rig.get("/api/state").await.json()["live"]["ended"].clone();
    let form = json!({"profile": all["profiles"][0]["id"], "review": true});
    let r = rig.post("/api/scan", &form).await;
    assert_eq!(r.status, 200, "{}", String::from_utf8_lossy(&r.body));
    rig.until("scanned", |s| s["live"]["ended"] != before).await;
    rig.get("/api/draft").await.json()
}

fn pdfs(rig: &Rig) -> Vec<String> {
    let docs = rig.core.recent();
    docs.iter().map(|v| v.name.clone()).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn pages_are_looked_at_before_they_are_saved() {
    let mut rig = start("review").await;
    rig.sign_in().await;
    rig.pair().await;
    assert_eq!(rig.get("/api/draft").await.json(), Value::Null);
    let d = review(&rig).await;
    let first = d["leaves"].as_array().unwrap().len();
    assert!(
        first >= 2 && pdfs(&rig).is_empty(),
        "nothing saved yet: {d}"
    );
    let page = format!("/api/draft/page/{}", d["leaves"][0]["id"]);
    let small = rig.get(&page).await;
    let big = rig.get(&format!("{page}/large")).await;
    assert_eq!((small.status, big.status), (200, 200));
    assert!(small.body.len() < big.body.len());
    assert_eq!(rig.get("/api/draft/page/99999").await.status, 404);

    // more pages for the same document
    let d = review(&rig).await;
    let mut leaves = d["leaves"].as_array().unwrap().clone();
    assert_eq!(leaves.len(), 2 * first);
    leaves.reverse();
    leaves[0]["turn"] = json!(90);
    leaves[1]["keep"] = json!(false);
    let r = rig.post("/api/draft", &json!(leaves)).await;
    assert_eq!(r.json()["leaves"], json!(leaves));
    let short = json!(leaves[1..]);
    assert_eq!(rig.post("/api/draft", &short).await.status, 409);

    let ended = rig.get("/api/state").await.json()["live"]["ended"].clone();
    let r = rig
        .post("/api/draft/save", &json!({"name": "../Brief: 1"}))
        .await;
    assert_eq!(r.status, 200);
    let s = rig.until("saved", |s| s["live"]["ended"] != ended).await;
    assert_eq!(
        (&s["draft"], &s["live"]["error"]),
        (&Value::Null, &Value::Null)
    );
    let docs = rig.get("/api/documents").await.json();
    assert_eq!(docs[0]["pages"], json!(leaves.len() - 1), "{docs}");
    assert_eq!(pdfs(&rig), ["Brief 1.pdf"]);
    assert_eq!(rig.core.held_pages(), 0);
    let r = rig.post("/api/draft/save", &json!({})).await;
    assert_eq!(r.status, 409);

    // left out altogether: asked, not saved; then thrown away
    let d = review(&rig).await;
    let mut leaves = d["leaves"].as_array().unwrap().clone();
    leaves.iter_mut().for_each(|l| l["keep"] = json!(false));
    rig.post("/api/draft", &json!(leaves)).await;
    assert_eq!(rig.post("/api/draft/save", &json!({})).await.status, 422);
    let origin = format!("Origin: http://127.0.0.1:{}\r\n", rig.web.port);
    let r = rig.send("DELETE", "/api/draft", &origin, "").await;
    assert_eq!(r.status, 200);
    assert_eq!((rig.core.held_pages(), pdfs(&rig).len()), (0, 1));
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_scan_nobody_looks_at_is_saved_in_the_end() {
    let mut rig = start_with("forgotten", Duration::from_millis(400)).await;
    rig.sign_in().await;
    rig.pair().await;
    review(&rig).await;
    // the browser is closed
    for _ in 0..2400 {
        if !pdfs(&rig).is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(pdfs(&rig).len(), 1);
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_waiting_scan_is_saved_when_the_service_stops() {
    let mut rig = start("stopped").await;
    rig.sign_in().await;
    rig.pair().await;
    review(&rig).await;
    let core = rig.core.clone();
    rig.stop().await;
    assert_eq!((core.recent_entries().len(), core.held_pages()), (1, 0));
}

#[tokio::test(flavor = "multi_thread")]
async fn places_to_save_to_are_set_up_in_the_browser() {
    let mut rig = start("places").await;
    rig.sign_in().await;
    let all = rig.get("/api/profiles").await.json();
    let text = |r: &Reply| String::from_utf8_lossy(&r.body).into_owned();
    let mut p = all["profiles"][0].clone();
    for k in ["automatic", "active", "path", "has"] {
        p.as_object_mut().unwrap().remove(k);
    }
    let id = p["id"].as_str().unwrap().to_owned();
    p["to"]["webdav"] = json!(true);
    p["to"]["webdav_url"] = json!("https://cloud.example/dav");
    p["to"]["webdav_user"] = json!("lecto");
    let r = rig.post("/api/profiles", &json!({"profile": p})).await;
    assert_eq!(r.status, 422, "no password yet");
    let word = "made-up-dav-word";
    let typed = json!({"profile": p, "secrets": {"webdav_password": word}});
    let r = rig.post("/api/profiles", &typed).await;
    assert_eq!(r.status, 200, "{}", text(&r));
    assert!(!text(&r).contains(word), "never shown again");
    assert_eq!(r.json()["profiles"][0]["has"]["webdav"], true);
    // there at the next start, and not in the settings
    let file = rig.dir.join(config::SECRETS);
    let f = config::read_secrets(&file, true).unwrap();
    assert_eq!(f.profiles[&id].webdav_password.as_deref(), Some(word));
    let settings = std::fs::read_to_string(rig.dir.join("settings.json")).unwrap();
    assert!(!settings.contains(word));

    // kept when nothing is typed, but only for the same server
    let same = json!({"profile": p});
    assert_eq!(rig.post("/api/profiles", &same).await.status, 200);
    let mut moved = p.clone();
    moved["to"]["webdav_url"] = json!("https://other.example/dav");
    let moved = json!({"profile": moved, "what": "webdav"});
    let r = rig.post("/api/check", &moved).await;
    assert!(
        r.status == 422 && text(&r).contains(&lectoscan_app::i18n::t("web.secret_again")),
        "{}",
        text(&r)
    );

    // a check says why not
    let mut near = p.clone();
    near["to"]["webdav_url"] = json!(format!("http://127.0.0.1:{}/x", rig.web.port));
    let near = json!({"profile": near, "what": "webdav", "secrets": {"webdav_password": "x"}});
    let r = rig.post("/api/check", &near).await;
    assert_eq!(r.status, 422, "{}", text(&r));

    p["to"]["webdav"] = json!(false);
    let r = rig.post("/api/profiles", &json!({"profile": p})).await;
    assert_eq!(r.json()["profiles"][0]["has"]["webdav"], false);
    let f = config::read_secrets(&file, true).unwrap();
    assert!(!f.profiles.contains_key(&id));
    let log = rig.get("/api/log").await.json().to_string();
    assert!(!log.contains(word));
    rig.stop().await;
}

/// The profile at `i` as the page sends it back.
async fn form(rig: &Rig, i: usize) -> Value {
    let mut p = rig.get("/api/profiles").await.json()["profiles"][i].clone();
    for k in ["automatic", "active", "path", "has"] {
        p.as_object_mut().unwrap().remove(k);
    }
    p
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stored_token_goes_to_no_other_server_and_outlives_a_jpeg_profile() {
    let mut rig = start("token").await;
    rig.sign_in().await;
    let mut p = form(&rig, 0).await;
    let id = p["id"].as_str().unwrap().to_owned();
    p["to"]["paperless"] = json!(true);
    p["to"]["paperless_url"] = json!("https://paper.example");
    let token = "made-up-paper-token";
    let typed = json!({"profile": p, "secrets": {"paperless_token": token}});
    assert_eq!(rig.post("/api/profiles", &typed).await.status, 200);

    // not by a check of a place that is switched off
    let mut off = p.clone();
    off["to"]["paperless"] = json!(false);
    off["to"]["paperless_url"] = json!("https://other.example");
    let r = rig
        .post("/api/check", &json!({"profile": off, "what": "paperless"}))
        .await;
    let again = lectoscan_app::i18n::t("web.secret_again");
    assert!(
        r.status == 422 && String::from_utf8_lossy(&r.body).contains(&again),
        "{}",
        String::from_utf8_lossy(&r.body)
    );
    // not by way of a JPEG profile, which sends nothing there
    let mut jpeg = p.clone();
    jpeg["format"] = json!("jpeg");
    let mut moved = jpeg.clone();
    moved["to"]["paperless_url"] = json!("https://other.example");
    let r = rig.post("/api/profiles", &json!({"profile": moved})).await;
    assert_eq!(r.status, 422);

    // JPEG and back: the next start still finds the token
    for p in [&jpeg, &p] {
        let r = rig.post("/api/profiles", &json!({"profile": p})).await;
        assert_eq!(r.status, 200);
        assert_eq!(r.json()["profiles"][0]["has"]["paperless"], true);
        let f = config::read_secrets(&rig.dir.join(config::SECRETS), true).unwrap();
        assert_eq!(f.profiles[&id].paperless_token.as_deref(), Some(token));
    }
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_profile_of_the_same_name_takes_no_secrets_away() {
    let mut rig = start("same-name").await;
    rig.sign_in().await;
    let p = form(&rig, 0).await;
    let name = p["name"].as_str().unwrap().to_owned();
    let file = rig.dir.join(config::SECRETS);
    // under its name, as the guide shows it
    let token = [("paperless_token", Some("made-up-paper-token"))];
    config::store_profile_secrets(&file, &name, &token).unwrap();
    let kept = |what: &str| {
        let f = config::read_secrets(&file, true).unwrap();
        assert!(f.profiles.contains_key(&name), "{what}: {:?}", f.profiles);
    };
    let mut new = p.clone();
    new["id"] = json!("");
    let r = rig.post("/api/profiles", &json!({"profile": new})).await;
    assert_eq!(r.status, 200);
    kept("a new one");
    let all = r.json();
    let last = all["profiles"].as_array().unwrap().len() - 1;
    let mut second = form(&rig, last).await;
    second["name"] = json!("Other");
    let r = rig.post("/api/profiles", &json!({"profile": second})).await;
    assert_eq!(r.status, 200);
    kept("renamed away");
    second["name"] = json!(name);
    let r = rig.post("/api/profiles", &json!({"profile": second})).await;
    assert_eq!(r.status, 200);
    kept("renamed to it");
    let origin = format!("Origin: http://127.0.0.1:{}\r\n", rig.web.port);
    let path = format!("/api/profiles/{}", second["id"].as_str().unwrap());
    assert_eq!(rig.send("DELETE", &path, &origin, "").await.status, 200);
    kept("deleted");
    rig.stop().await;
}

/// Puts a file where a folder should be: nothing can be saved there.
fn block(folder: &std::path::Path) {
    let _ = std::fs::remove_dir_all(folder);
    std::fs::write(folder, "").unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn pages_that_cannot_be_saved_wait_on_and_keep_their_turns_and_name() {
    let mut rig = start("full").await;
    rig.sign_in().await;
    rig.pair().await;
    let d = review(&rig).await;
    let mut leaves = d["leaves"].as_array().unwrap().clone();
    leaves.reverse();
    leaves.iter_mut().for_each(|l| l["turn"] = json!(90));
    let v = rig.post("/api/draft", &json!(leaves)).await.json()["version"].clone();
    let (scans, fallback) = (rig.dir.join("scans"), config::fallback_folder(&rig.dir));
    block(&scans);
    block(&fallback);
    let save = json!({"name": "Mine", "version": v});
    assert_eq!(rig.post("/api/draft/save", &save).await.status, 200);
    let s = rig
        .until("back again", |s| {
            s["live"]["running"] == false
                && s["live"]["error"] != Value::Null
                && s["draft"] != Value::Null
        })
        .await;
    assert_eq!(rig.core.held_pages(), leaves.len(), "{s}");
    let d = rig.get("/api/draft").await.json();
    assert_eq!(d["leaves"], json!(leaves), "as they were");

    // another browser with an older view neither saves nor drops them
    assert_eq!(rig.post("/api/draft/save", &save).await.status, 409);
    let origin = format!("Origin: http://127.0.0.1:{}\r\n", rig.web.port);
    let r = rig
        .send("DELETE", "/api/draft?version=1", &origin, "")
        .await;
    assert_eq!(r.status, 409);
    assert_eq!(rig.core.held_pages(), leaves.len());

    // the fallback folder works again: saved there as chosen
    std::fs::remove_file(&fallback).unwrap();
    let save = json!({"name": "Mine", "version": d["version"]});
    assert_eq!(rig.post("/api/draft/save", &save).await.status, 200);
    rig.until("saved", |s| {
        s["live"]["running"] == false && s["draft"] == Value::Null
    })
    .await;
    let file = std::fs::read(fallback.join("Mine.pdf")).unwrap();
    let text = String::from_utf8_lossy(&file);
    assert_eq!(text.matches("/Rotate 90").count(), leaves.len());
    assert_eq!(rig.core.held_pages(), 0);
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_document_that_waits_for_a_place_is_shown_tried_and_thrown_away() {
    let mut rig = start_core(empty("outbox"), web::REVIEW_WAIT, |c| c.with_outbox(true)).await;
    rig.sign_in().await;
    rig.pair().await;
    let s = rig.get("/api/state").await.json();
    assert_eq!(s["unsent"], json!([]));
    let (scans, fallback) = (rig.dir.join("scans"), config::fallback_folder(&rig.dir));
    let profile = s_profile(&rig).await;
    let folder = scans.join(&profile.1);
    std::fs::create_dir_all(&scans).unwrap();
    block(&folder);
    block(&fallback);
    let scan = json!({"profile": profile.0, "review": false});
    for n in 1..=2 {
        assert_eq!(rig.post("/api/scan", &scan).await.status, 200);
        let s = rig
            .until("waits", |s| {
                // told a moment after it is kept, when the saving behind is over
                s["live"]["running"] == false
                    && s["live"]["behind"] == 0
                    && s["unsent"].as_array().unwrap().len() == n
            })
            .await;
        let why = s["live"]["error"].as_str().unwrap_or_default();
        // another test may switch the language meanwhile
        let told = |l| why.contains(&lectoscan_app::i18n::text(l, "unsent.again"));
        assert!(Lang::ALL.into_iter().any(told), "{s}");
        assert_eq!(s["unsent"][0]["reason"], s["unsent"][n - 1]["reason"]);
        rig.h.pages(1);
        rig.until("paper", |s| s["paper"] == true).await;
    }
    assert_eq!(rig.core.held_pages(), 0, "the documents are safe");
    let s = rig.get("/api/state").await.json();
    let id = |i: usize| format!("/api/unsent/{}", s["unsent"][i]["id"].as_str().unwrap());
    let file = rig.get(&id(0)).await;
    assert_eq!(file.header("content-type"), Some("application/pdf"));
    assert!(file.body.starts_with(b"%PDF"));
    // only for this page, and only what waits
    assert_eq!(
        rig.send("DELETE", &id(0), "Origin: http://x\r\n", "")
            .await
            .status,
        403
    );
    for path in [
        "/api/unsent/1-1",
        "/api/unsent/../secrets.json",
        "/api/unsent/",
    ] {
        assert_eq!(rig.get(path).await.status, 404, "{path}");
    }
    let origin = format!("Origin: http://127.0.0.1:{}\r\n", rig.web.port);
    assert_eq!(rig.send("DELETE", &id(0), &origin, "").await.status, 200);
    assert_eq!(rig.send("DELETE", &id(0), &origin, "").await.status, 404);
    std::fs::remove_file(&folder).unwrap();
    assert_eq!(rig.post(&id(1), &json!({})).await.status, 200);
    rig.until("sent", |s| s["unsent"] == json!([])).await;
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 1);
    let docs = rig.get("/api/documents").await.json();
    assert_eq!(docs.as_array().unwrap().len(), 1, "{docs}");
    rig.stop().await;
}

/// The first profile's id and its folder below the scans folder.
async fn s_profile(rig: &Rig) -> (String, String) {
    let p = rig.core.settings().profiles[0].clone();
    let name = p.folder.file_name().unwrap().to_string_lossy().into_owned();
    (p.id, name)
}

#[tokio::test(flavor = "multi_thread")]
async fn the_browser_scans_the_next_stack_while_the_last_one_is_saved() {
    let slow = Duration::from_secs(4);
    let mut rig = start_core(empty("behind"), web::REVIEW_WAIT, |c| {
        c.with_paperless_timeout(slow)
    })
    .await;
    rig.sign_in().await;
    rig.pair().await;
    // a server that never answers: saving takes until Lectoscan gives up and takes the folder
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let mut p = rig.core.settings().profiles[0].clone();
    p.paperless_url = format!("http://{}", server.local_addr().unwrap());
    p.set_targets(vec![SaveTarget::Paperless]);
    let id = p.id.clone();
    let secrets = NewSecrets {
        token: Some("made-up"),
        ..NewSecrets::default()
    };
    rig.core.save_profile_all(p, &secrets).unwrap();
    let scan = json!({"profile": id, "review": false});
    assert_eq!(rig.post("/api/scan", &scan).await.status, 200);
    let s = rig
        .until("saved behind", |s| {
            s["live"]["behind"] == 1 && s["live"]["running"] == false
        })
        .await;
    assert_eq!(s["live"]["ended"], 0, "{s}");
    rig.h.pages(1);
    rig.until("paper", |s| s["paper"] == true).await;
    assert_eq!(rig.post("/api/scan", &scan).await.status, 200);
    let s = rig.until("both wait", |s| s["live"]["behind"] == 2).await;
    assert_eq!(s["live"]["ended"], 0, "{s}");
    let s = rig
        .until("both are over", |s| {
            s["live"]["ended"] == 2 && s["live"]["behind"] == 0
        })
        .await;
    // how both ended is told together
    assert_eq!(s["live"]["saved"].as_array().unwrap().len(), 2, "{s}");
    assert_eq!(rig.core.held_pages(), 0);
    rig.stop().await;
}

/// A PDF whose only page has no picture.
const BLANK_PDF: &str = "%PDF-1.4\n1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n2 0 obj\n<< /Type \
    /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n3 0 obj\n<< /Type /Page /Parent 2 0 R \
    /MediaBox [0 0 100 100] >>\nendobj\nxref\n0 4\n0000000000 65535 f \n0000000009 \
    00000 n \n0000000058 00000 n \n0000000115 00000 n \ntrailer\n<< /Size 4 /Root 1 0 \
    R >>\nstartxref\n186\n%%EOF\n";

#[tokio::test(flavor = "multi_thread")]
async fn a_finished_pdf_gets_its_text_in_the_browser() {
    let mut rig = start("pdf-text").await;
    let origin = format!("Origin: http://127.0.0.1:{}\r\n", rig.web.port);
    let r = rig.send("POST", "/api/ocr", &origin, BLANK_PDF).await;
    assert_eq!(r.status, 401, "only for those signed in");
    rig.sign_in().await;
    let other = "Origin: http://example.com\r\n";
    let r = rig.send("POST", "/api/ocr", other, BLANK_PDF).await;
    assert_eq!(r.status, 403, "not from another site");

    let r = rig.send("POST", "/api/ocr", &origin, BLANK_PDF).await;
    assert_eq!((r.status, r.body.as_slice()), (200, BLANK_PDF.as_bytes()));
    assert_eq!(r.header("content-type"), Some("application/pdf"));
    assert_eq!(r.header("lectoscan-pages"), Some("1"));
    assert_eq!(r.header("lectoscan-pages-added"), Some("0"));

    let r = rig.send("POST", "/api/ocr", &origin, "no pdf").await;
    assert_eq!(r.status, 422);
    assert_eq!(r.json()["error"], t("pdf_text.error.no_pdf"));
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_scan_the_service_did_not_get_to_save_is_saved_at_the_next_start() {
    let dir = empty("crash");
    let (ep, h) = FakeScanner::start().await;
    let page = image::RgbImage::from_pixel(600, 800, image::Rgb([240; 3]));
    h.images(
        vec![lectoscan_doc::page::encode_rgb(&page, 90).unwrap()],
        600,
        800,
    );
    h.pages(2);
    let dirs = AppDirs { base: dir.clone() };
    let core = Core::with_endpoint(dirs, ep).with_rescue();
    std::fs::write(dir.join("identity.json"), IDENTITY).unwrap();
    core.connect().await;
    let n = core.scan(lectoscan_net::Trigger::Pc).await.pages.len();
    assert!(n > 0);
    // the power goes: nobody saved or discarded them
    drop(core);
    std::fs::remove_file(dir.join("identity.json")).unwrap();

    let mut rig = start_in(dir, web::REVIEW_WAIT).await;
    rig.sign_in().await;
    let s = rig.until("saved", |s| s["rescued"]["saved"] == n).await;
    assert_eq!(s["rescued"]["left"], 0);
    assert_eq!(s["rescued"]["cut"], false);
    assert_eq!((pdfs(&rig).len(), rig.core.held_pages()), (1, 0));
    assert_eq!(rig.post("/api/rescued", &json!({})).await.status, 200);
    let s = rig.get("/api/state").await.json();
    assert_eq!(s["rescued"]["saved"], 0, "read");
    rig.stop().await;
}

/// An iX1600 nobody uses is left alone, also with a page open; somebody at the page wakes it.
#[tokio::test(flavor = "multi_thread")]
async fn the_scanner_rests_until_somebody_uses_the_page() {
    let rest = Duration::from_millis(500);
    let dir = empty("rest");
    // host port 0: a free one, as other tests listen at the same time
    let port = IDENTITY.replace("55265", "0");
    assert_ne!(port, IDENTITY);
    std::fs::write(dir.join("identity.json"), port).unwrap();
    let mut rig = start_core(dir, web::REVIEW_WAIT, |c| c.with_rest_after(rest)).await;
    rig.sign_in().await;
    rig.until("connected", |s| s["connected"] == true).await;
    let asked = |rig: &Rig| rig.h.cdbs().iter().filter(|c| c[0] == 0xC2).count();
    rig.h.tell(0x30).await;
    tokio::time::sleep(rest * 4).await;
    let before = asked(&rig);
    for _ in 0..10 {
        rig.get("/api/state").await;
        tokio::time::sleep(rest / 5).await;
    }
    assert_eq!(asked(&rig), before, "an open page alone does not count");
    rig.get("/").await;
    tokio::time::sleep(rest / 2).await;
    assert!(asked(&rig) > before);
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn several_documents_come_as_one_zip_and_can_be_deleted() {
    let mut rig = start("several").await;
    rig.sign_in().await;
    rig.pair().await;
    let profile = rig.get("/api/profiles").await.json()["profiles"][0]["id"].clone();
    for n in 1..=3 {
        rig.h.pages(1);
        let r = rig.post("/api/scan", &json!({"profile": profile})).await;
        assert_eq!(r.status, 200);
        rig.until("scanned", |s| {
            s["live"]["ended"] == n && s["live"]["running"] == false && s["live"]["behind"] != 1
        })
        .await;
    }
    let mut docs = rig.get("/api/documents").await.json();
    for _ in 0..200 {
        if docs.as_array().unwrap().len() == 3 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        docs = rig.get("/api/documents").await.json();
    }
    let id = |i: usize| docs[i]["id"].as_u64().unwrap();
    let file = |i: usize| rig.core.recent_entry(id(i)).unwrap().files[0].clone();
    let files = [file(0), file(1), file(2)];

    let r = rig
        .get(&format!("/api/documents/zip/{},{}", id(0), id(1)))
        .await;
    assert_eq!(
        (r.status, r.header("content-type")),
        (200, Some("application/zip"))
    );
    assert_eq!(r.header("content-length"), Some(&*r.body.len().to_string()));
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(&r.body)).unwrap();
    assert_eq!(zip.len(), 2);
    let mut first = Vec::new();
    std::io::Read::read_to_end(&mut zip.by_index(0).unwrap(), &mut first).unwrap();
    assert_eq!(first, std::fs::read(&files[0]).unwrap());
    for bad in ["", "x", "999999", "1,", "../1"] {
        let r = rig.get(&format!("/api/documents/zip/{bad}")).await;
        assert_eq!(r.status, 404, "{bad}");
    }
    let r = rig
        .get(&format!("/api/documents/zip/{},{}/check", id(0), id(1)))
        .await;
    assert!(r.status == 200 && r.json()["size"].as_u64() > Some(0));
    let r = rig.get("/api/documents/zip/999999/check").await;
    assert!(
        r.status == 404 && r.json()["error"].is_string(),
        "said on the page"
    );

    // another page cannot delete, nor can anyone who is not signed in
    let gone = format!("/api/documents/{}", id(0));
    let r = rig
        .send("DELETE", &gone, "Origin: http://evil.test\r\n", "")
        .await;
    assert_eq!(r.status, 403);
    let cookie = std::mem::take(&mut rig.cookie);
    assert_eq!(rig.send("DELETE", &gone, "", "").await.status, 401);
    assert!(files[0].is_file());
    rig.cookie = cookie;
    assert_eq!(rig.send("DELETE", &gone, "", "").await.status, 200);
    assert!(!files[0].exists() && files[1].is_file() && files[2].is_file());
    assert_eq!(rig.send("DELETE", &gone, "", "").await.status, 422);
    assert_eq!(
        rig.get("/api/documents")
            .await
            .json()
            .as_array()
            .unwrap()
            .len(),
        2
    );
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_scan_is_cancelled_in_the_browser_and_keeps_its_pages() {
    let mut rig = start("cancel").await;
    rig.sign_in().await;
    rig.pair().await;
    let id = rig.core.settings().profile;
    let scan = json!({"profile": id, "review": false});
    let cancel = async |id: &Value| {
        let r = rig.post("/api/scan/cancel", &json!({ "id": id })).await;
        assert_eq!(r.status, 200);
        r.json()["cancelled"] == true
    };
    assert!(!cancel(&json!(1)).await, "nothing runs");
    let s = rig.get("/api/state").await.json();
    assert_eq!(s["live"]["cancel"], Value::Null);
    let r = rig
        .send(
            "POST",
            "/api/scan/cancel",
            "Origin: http://192.0.2.1
",
            r#"{"id":1}"#,
        )
        .await;
    assert_eq!(r.status, 403, "only this page");

    // between two sheets
    rig.h.pages(5);
    rig.h.feed_delay(Duration::from_millis(400));
    rig.until("paper", |s| s["paper"] == true).await;
    assert_eq!(rig.post("/api/scan", &scan).await.status, 200);
    while rig.h.sheets_fed() < 2 {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let s = rig.get("/api/state").await.json();
    let first = s["live"]["cancel"]["id"].clone();
    assert_eq!(s["live"]["cancel"]["asked"], false, "{s}");
    assert!(cancel(&first).await && cancel(&first).await, "twice");
    let s = rig.get("/api/state").await.json();
    assert_eq!(s["live"]["cancel"]["asked"], true, "{s}");
    assert_eq!(s["live"]["cancel"]["runs_out"], true, "{s}");
    let s = rig
        .until("saved", |s| {
            s["live"]["ended"] == 1 && s["live"]["running"] == false
        })
        .await;
    // the scanner pulls the stack through: nothing is missing
    assert_eq!(s["live"]["error"], Value::Null, "{s}");
    assert_eq!(s["live"]["cancel"], Value::Null);
    let docs = rig.get("/api/documents").await.json();
    assert_eq!(docs[0]["pages"], 10, "{docs}");

    // the click that comes late leaves the next scan alone
    rig.h.pages(3);
    rig.until("paper", |s| s["paper"] == true).await;
    assert_eq!(rig.post("/api/scan", &scan).await.status, 200);
    let s = rig
        .until("the next one", |s| !s["live"]["cancel"].is_null())
        .await;
    assert_ne!(s["live"]["cancel"]["id"], first);
    assert!(!cancel(&first).await, "that one is over");
    let s = rig.until("saved", |s| s["live"]["ended"] == 2).await;
    assert_eq!(s["live"]["error"], Value::Null, "{s}");
    let docs = rig.get("/api/documents").await.json();
    assert_eq!(docs[0]["pages"], 6, "{docs}");

    // while it connects: no error, nor what was told of the scan before
    rig.until("idle", |s| s["live"]["running"] == false).await;
    rig.h.pages(0);
    assert_eq!(rig.post("/api/scan", &scan).await.status, 200);
    let s = rig
        .until("an empty feeder", |s| s["live"]["ended"] == 3)
        .await;
    assert!(s["live"]["error"].is_string(), "{s}");
    rig.h.pages(2);
    rig.core.shutdown().await;
    rig.h.stall_control(0x11);
    assert_eq!(rig.post("/api/scan", &scan).await.status, 200);
    let s = rig
        .until("connecting", |s| !s["live"]["cancel"].is_null())
        .await;
    assert!(cancel(&s["live"]["cancel"]["id"]).await);
    let s = rig
        .until("ready", |s| {
            s["live"]["ended"] == 4 && s["live"]["running"] == false
        })
        .await;
    assert_eq!(
        (&s["live"]["error"], &s["live"]["saved"]),
        (&Value::Null, &json!([])),
        "{s}"
    );
    rig.h.stall_control(0);
    rig.until("connected", |s| s["connected"] == true).await;
    assert_eq!(rig.post("/api/scan", &scan).await.status, 200);
    rig.until("saved", |s| s["live"]["ended"] == 5).await;
    let docs = rig.get("/api/documents").await.json();
    assert_eq!(
        (docs.as_array().unwrap().len(), &docs[0]["pages"]),
        (3, &json!(4))
    );
    assert_eq!(rig.core.held_pages(), 0);
    rig.stop().await;
}

/// A scanner that does not tell the profile chosen on it: the page says which one the button takes.
#[tokio::test(flavor = "multi_thread")]
async fn the_profile_for_the_scan_button_is_chosen_on_the_page() {
    let mut rig = start("button-profile").await;
    rig.sign_in().await;
    rig.pair().await;
    let all = rig.get("/api/profiles").await.json();
    assert_eq!(all["panel_chooses"], true, "the iX1600 tells");
    let second = all["profiles"][1]["id"].clone();
    assert_ne!(json!(rig.core.settings().profile), second);
    let form = json!({ "id": second });
    let all = rig.post("/api/profiles/active", &form).await.json();
    assert_eq!(json!(rig.core.settings().profile), second);
    assert_eq!(all["profiles"][1]["active"], true);
    let r = rig
        .post("/api/profiles/active", &json!({"id": "gone"}))
        .await;
    assert_ne!(r.status, 200);
}

/// The secret of the notifications is kept in the secrets file and never shown again.
#[tokio::test(flavor = "multi_thread")]
async fn notifications_are_set_up_on_the_page() {
    let mut rig = start("push").await;
    rig.sign_in().await;
    let p = rig.get("/api/push").await.json();
    assert_eq!(
        (&p["push"]["service"], &p["has_token"]),
        (&json!("off"), &json!(false))
    );
    let gotify = |token: &str| json!({"push": {"service": "gotify", "server": "http://127.0.0.1:1", "to": "", "saved": true}, "token": token});
    let r = rig.post("/api/push", &gotify("")).await;
    assert_ne!(r.status, 200, "Gotify needs a token");
    let r = rig.post("/api/push", &gotify("made-up-token")).await;
    assert_eq!(r.status, 200);
    let p = rig.get("/api/push").await.json();
    assert_eq!(
        (&p["push"]["service"], &p["has_token"]),
        (&json!("gotify"), &json!(true))
    );
    assert!(!p.to_string().contains("made-up-token"));
    let file = std::fs::read_to_string(rig.dir.join("secrets.json")).unwrap();
    assert!(file.contains("made-up-token"));
    // an empty field keeps it, nobody there is an error that names no address
    assert_eq!(rig.post("/api/push", &gotify("")).await.status, 200);
    let r = rig.post("/api/push/test", &gotify("")).await;
    assert_ne!(r.status, 200);
    let off =
        json!({"push": {"service": "off", "server": "", "to": "", "saved": false}, "token": ""});
    assert_eq!(rig.post("/api/push", &off).await.status, 200);
    let file = std::fs::read_to_string(rig.dir.join("secrets.json")).unwrap();
    assert!(!file.contains("made-up-token"));
}
