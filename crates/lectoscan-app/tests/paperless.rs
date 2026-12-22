//! Paperless-ngx as a destination, against a small HTTP server in the test that answers like
//! Paperless-ngx (or fails like it): the upload with token, title and looked-up ids, the PDF kept
//! in the folder when sending fails (401, 500, no answer, no server), the token never in the
//! settings, the log or the diagnostics, and the token's place in the credential store.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use lectoscan_app::core::{AppDirs, Core, Saved};
use lectoscan_app::diag::Environment;
use lectoscan_app::i18n::{Lang, set_language};
use lectoscan_app::paperless::{self, Server};
use lectoscan_app::profiles::{Destination, Format, PdfProtection, Profile, SaveTarget};
use lectoscan_app::secrets::{Kind, MemoryStore, SecretStore};
use lectoscan_net::Trigger;
use lectoscan_net::fake::{FakeHandle, FakeScanner};

/// Made up for the tests (Paperless-ngx tokens are 40 hex digits).
const TOKEN: &str = "0123456789abcdef0123456789abcdef01234567";
const TASK: &str = "2f1d9a3c-0c5e-4b7a-9d61-5e3f8a7b6c40";

const IDENTITY: &str = r#"{
  "host_id": "1122334455667788",
  "host_mac": "020000000001",
  "host_port": 55265,
  "json_calls": [
    {"sub": "0x0410", "request": {"current_user_id": "user-1"}},
    {"sub": "0x0610", "request": {"prof_id": "prof-1"}}
  ]
}"#;

/// One request the mock server received.
#[derive(Debug, Clone)]
struct Request {
    method: String,
    /// Path with the query.
    target: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Request {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

/// What the mock server answers.
enum Reply {
    /// Status, extra headers and a JSON body.
    Json(u16, Vec<(&'static str, &'static str)>, String),
    /// Reads the request and never answers.
    Hang,
}

/// A tiny HTTP/1.1 server on 127.0.0.1 (one request per connection).
struct Mock {
    url: String,
    seen: Arc<Mutex<Vec<Request>>>,
}

impl Mock {
    fn start(answer: impl Fn(&Request) -> Reply + Send + Sync + 'static) -> Mock {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        let answer = Arc::new(answer);
        std::thread::spawn(move || {
            for conn in listener.incoming() {
                let Ok(conn) = conn else { continue };
                let log = log.clone();
                let answer = answer.clone();
                std::thread::spawn(move || serve(conn, &log, &*answer));
            }
        });
        Mock { url, seen }
    }

    fn requests(&self) -> Vec<Request> {
        self.seen.lock().unwrap().clone()
    }
}

fn serve(mut conn: TcpStream, log: &Mutex<Vec<Request>>, answer: &dyn Fn(&Request) -> Reply) {
    let Some(req) = read_request(&mut conn) else {
        return;
    };
    log.lock().unwrap().push(req.clone());
    match answer(&req) {
        Reply::Hang => std::thread::sleep(Duration::from_secs(10)),
        Reply::Json(status, headers, body) => {
            let mut head = format!(
                "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n",
                body.len()
            );
            for (n, v) in headers {
                head.push_str(&format!("{n}: {v}\r\n"));
            }
            head.push_str("\r\n");
            let _ = conn.write_all(head.as_bytes());
            let _ = conn.write_all(body.as_bytes());
        }
    }
}

fn read_request(conn: &mut TcpStream) -> Option<Request> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    let head_end = loop {
        let n = conn.read(&mut chunk).ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
    let mut lines = head.split("\r\n");
    let mut first = lines.next()?.split(' ');
    let method = first.next()?.to_owned();
    let target = first.next()?.to_owned();
    let headers: Vec<(String, String)> = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(n, v)| (n.trim().to_owned(), v.trim().to_owned()))
        .collect();
    let len: usize = headers
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, v)| v.parse().ok())
        .unwrap_or(0);
    let mut body = buf[head_end..].to_vec();
    while body.len() < len {
        let n = conn.read(&mut chunk).ok()?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..n]);
    }
    Some(Request {
        method,
        target,
        headers,
        body,
    })
}

fn json(body: &str) -> Reply {
    Reply::Json(200, Vec::new(), body.to_owned())
}

/// Answers like Paperless-ngx: knows the correspondent "Stadtwerke" (4) and the tags
/// "Rechnung" (7) and "Steuer" (9), no document types; takes every upload.
fn paperless_like(req: &Request) -> Reply {
    let t = req.target.as_str();
    if req.header("authorization") != Some(&format!("Token {TOKEN}")) {
        return Reply::Json(401, Vec::new(), r#"{"detail":"Invalid token."}"#.into());
    }
    let found = |id: u32, name: &str| {
        json(&format!(
            r#"{{"count":1,"results":[{{"id":{id},"name":"{name}"}}]}}"#
        ))
    };
    let none = || json(r#"{"count":0,"results":[]}"#);
    match (req.method.as_str(), t) {
        ("GET", "/api/ui_settings/") => Reply::Json(
            200,
            vec![("X-Version", "3.6.2")],
            r#"{"user":{"id":2,"username":"lecto"},"settings":{"version":"3.6.2"}}"#.into(),
        ),
        ("GET", _) if t.starts_with("/api/correspondents/?name__iexact=Stadtwerke") => {
            found(4, "Stadtwerke")
        }
        ("GET", _) if t.starts_with("/api/tags/?name__iexact=Rechnung") => found(7, "Rechnung"),
        ("GET", _) if t.starts_with("/api/tags/?name__iexact=steuer") => found(9, "Steuer"),
        ("GET", _) if t.starts_with("/api/") => none(),
        ("POST", "/api/documents/post_document/") => json(&format!("\"{TASK}\"")),
        _ => Reply::Json(404, Vec::new(), "{}".into()),
    }
}

/// Answers like Paperless-ngx 3.6.2 for a user who may only add and view documents (as the guide
/// suggests): its own profile, nothing of the UI settings, correspondents, document types or
/// tags (403); takes every upload.
fn add_documents_only(req: &Request) -> Reply {
    let forbidden = || {
        Reply::Json(
            403,
            vec![("X-Version", "3.6.2")],
            r#"{"detail":"You do not have permission to perform this action."}"#.into(),
        )
    };
    if req.header("authorization") != Some(&format!("Token {TOKEN}")) {
        return Reply::Json(401, Vec::new(), r#"{"detail":"Invalid token."}"#.into());
    }
    match (req.method.as_str(), req.target.as_str()) {
        ("GET", "/api/profile/") => Reply::Json(
            200,
            vec![("X-Version", "3.6.2")],
            r#"{"email":"","password":"**********","first_name":"","last_name":"","social_accounts":[],"has_usable_password":true,"is_mfa_enabled":false}"#.into(),
        ),
        ("POST", "/api/documents/post_document/") => json(&format!("\"{TASK}\"")),
        ("GET", t) if t.starts_with("/api/") => forbidden(),
        _ => Reply::Json(404, Vec::new(), "{}".into()),
    }
}

fn temp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("lectoscan-paperless-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

struct Rig {
    core: Arc<Core>,
    store: Arc<MemoryStore>,
    fake: FakeHandle,
    dir: PathBuf,
}

/// A core with a fake scanner and an in-memory credential store, saving into `<dir>/out`
/// without cropping, turning and text recognition (fast); uploads give up after five seconds
/// (Windows tries a refused connection for about two).
async fn setup(name: &str) -> Rig {
    set_language(Lang::De);
    let dir = temp(name);
    std::fs::write(dir.join("identity.json"), IDENTITY).unwrap();
    let (ep, fake) = FakeScanner::start().await;
    let store = Arc::new(MemoryStore::default());
    let core = Arc::new(
        Core::with_endpoint(AppDirs { base: dir.clone() }, ep)
            .with_secret_store(store.clone() as Arc<dyn SecretStore>)
            .with_paperless_timeout(Duration::from_secs(5)),
    );
    let mut s = core.settings();
    s.folder = dir.join("out");
    s.crop = false;
    s.auto_rotate = false;
    s.ocr = false;
    core.set_settings(s).unwrap();
    Rig {
        core,
        store,
        fake,
        dir,
    }
}

fn page(shade: u8) -> Vec<u8> {
    let img = image::RgbImage::from_pixel(400, 600, image::Rgb([shade, 255 - shade, 128]));
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90)
        .encode_image(&img)
        .unwrap();
    out
}

/// Scans two pages; returns them in order, unturned.
async fn scan(r: &Rig) -> Vec<(u64, u16)> {
    r.fake.pages(1);
    r.fake.images(vec![page(10), page(200)], 400, 600);
    r.core.connect().await;
    let res = r.core.scan(Trigger::Pc).await;
    assert!(res.error.is_none(), "{:?}", res.error);
    res.pages.iter().map(|p| (p.id, 0)).collect()
}

/// Makes the active profile send to `url` (`dest`), with correspondent, type and tags, and
/// stores the token.
fn to_paperless(r: &Rig, url: &str, dest: Destination) -> Profile {
    let active = r.core.settings().active().unwrap().clone();
    let p = Profile {
        destination: dest,
        paperless_url: url.to_owned(),
        paperless_correspondent: "Stadtwerke".into(),
        paperless_document_type: "Brief".into(),
        paperless_tags: vec!["Rechnung".into(), " steuer ".into(), " ".into()],
        ..active
    };
    r.core
        .save_profile_secrets(p.clone(), None, Some(TOKEN))
        .unwrap();
    r.core.settings().active().unwrap().clone()
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

/// The log and the diagnostics hold neither the token nor anything of the address.
fn assert_no_secrets(r: &Rig, url: &str) {
    let text = r.core.diagnostics(&Environment {
        os: "Testsystem".into(),
        webview: None,
    });
    let host = url.trim_start_matches("http://");
    for s in [TOKEN, host, url] {
        assert!(!text.contains(s), "the diagnostics hold {s:?}:\n{text}");
    }
    let settings = std::fs::read_to_string(r.dir.join("settings.json")).unwrap();
    assert!(!settings.contains(TOKEN), "the token is in settings.json");
}

fn pdfs_in(dir: &std::path::Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .map(|d| {
            d.filter_map(Result::ok)
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

#[tokio::test]
async fn a_pdf_goes_to_paperless_with_title_token_and_the_known_names() {
    let mock = Mock::start(paperless_like);
    let r = setup("upload").await;
    to_paperless(&r, &mock.url, Destination::Paperless);
    let order = scan(&r).await;
    let saved = r.core.save_pdf(&order, Some("Strom März")).await.unwrap();
    assert_eq!(
        saved,
        Saved {
            path: None,
            paperless_task: Some(TASK.into()),
            paperless_missing: vec!["Brief".into()],
            paperless_not_allowed: Vec::new(),
            paperless_error: None,
            extract_notes: Vec::new(),
            copies: Vec::new(),
            target_errors: Vec::new(),
            files: Vec::new(),
            pages: order.len(),
            profile: r.core.settings().profile,
            extras: Default::default(),
        }
    );
    assert!(
        pdfs_in(&r.dir.join("out")).is_empty(),
        "nothing in the folder"
    );
    let note = saved.note().unwrap();
    assert!(note.contains(TASK) && note.contains("Brief"), "{note}");
    // listed as recently saved: no file, with the task and its title
    let recent = r.core.recent();
    assert_eq!(recent.len(), 1);
    assert!(recent[0].entry.files.is_empty());
    assert_eq!(recent[0].entry.paperless_task.as_deref(), Some(TASK));
    assert_eq!(recent[0].entry.destination, Destination::Paperless);
    assert_eq!(recent[0].name, "Strom März");
    assert!(!recent[0].missing);

    let reqs = mock.requests();
    let upload = reqs.iter().find(|q| q.method == "POST").expect("an upload");
    assert_eq!(upload.target, "/api/documents/post_document/");
    assert_eq!(
        upload.header("authorization"),
        Some(format!("Token {TOKEN}").as_str())
    );
    let ct = upload.header("content-type").unwrap();
    let boundary = ct.strip_prefix("multipart/form-data; boundary=").expect(ct);
    let body = &upload.body;
    let field = |name: &str, value: &str| {
        contains(
            body,
            format!("name=\"{name}\"\r\n\r\n{value}\r\n--{boundary}").as_bytes(),
        )
    };
    assert!(field("title", "Strom März"), "the title is the file name");
    assert!(field("correspondent", "4"));
    assert!(field("tags", "7") && field("tags", "9"), "both tags, by id");
    assert!(
        !contains(body, b"name=\"document_type\""),
        "an unknown type is left out"
    );
    assert!(
        !contains(body, b"name=\"created\""),
        "no date read from the document: Paperless-ngx finds one itself"
    );
    assert!(contains(
        body,
        b"name=\"document\"; filename=\"Strom M\xc3\xa4rz.pdf\"\r\nContent-Type: application/pdf\r\n\r\n%PDF-"
    ));
    // only our requests, all with the token, none following a redirect
    assert!(reqs.iter().all(|q| q.header("authorization").is_some()));
    assert_eq!(
        reqs.len(),
        5,
        "three lookups for four names (one empty), the upload: {reqs:#?}"
    );
    assert_no_secrets(&r, &mock.url);
    let _ = std::fs::remove_dir_all(&r.dir);
}

#[tokio::test]
async fn both_keeps_a_copy_in_the_folder() {
    let mock = Mock::start(paperless_like);
    let r = setup("both").await;
    to_paperless(&r, &mock.url, Destination::Both);
    let order = scan(&r).await;
    let saved = r.core.save_pdf(&order, Some("Kopie")).await.unwrap();
    assert_eq!(saved.path, Some(r.dir.join("out").join("Kopie.pdf")));
    assert_eq!(saved.paperless_task.as_deref(), Some(TASK));
    assert!(saved.paperless_error.is_none());
    let _ = std::fs::remove_dir_all(&r.dir);
}

/// The date read from the letter (here: typed in the review, as after reading it) goes along as
/// the document's `created` date, the day only; the PDF in the folder carries it as `dc:date`.
#[tokio::test]
async fn the_letters_date_goes_to_paperless_as_created() {
    let mock = Mock::start(paperless_like);
    let r = setup("created").await;
    to_paperless(&r, &mock.url, Destination::Both);
    let order = scan(&r).await;
    let ids: Vec<u64> = order.iter().map(|(id, _)| *id).collect();
    let mut values = std::collections::BTreeMap::new();
    values.insert("date".to_owned(), "3.11.2026".to_owned());
    r.core.review_set(None, &ids, &values).unwrap();
    let saved = r.core.save_pdf(&order, Some("Brief")).await.unwrap();
    assert_eq!(saved.paperless_task.as_deref(), Some(TASK));
    let reqs = mock.requests();
    let upload = reqs.iter().find(|q| q.method == "POST").expect("an upload");
    let ct = upload.header("content-type").unwrap();
    let boundary = ct.strip_prefix("multipart/form-data; boundary=").expect(ct);
    assert!(
        contains(
            &upload.body,
            format!("name=\"created\"\r\n\r\n2026-11-03\r\n--{boundary}").as_bytes()
        ),
        "the letter's date as created"
    );
    let pdf = std::fs::read(saved.path.unwrap()).unwrap();
    assert!(contains(
        &pdf,
        b"<dc:date><rdf:Seq><rdf:li>2026-11-03</rdf:li></rdf:Seq></dc:date>"
    ));
    let _ = std::fs::remove_dir_all(&r.dir);
}

/// Makes the active profile save into the folders `folders` (below the test folder) and send to
/// Paperless-ngx at `url`.
fn to_folders_and_paperless(r: &Rig, url: &str, folders: &[&str]) {
    let mut p = to_paperless(r, url, Destination::Both);
    let mut targets: Vec<SaveTarget> = folders
        .iter()
        .map(|f| SaveTarget::folder(r.dir.join(f)))
        .collect();
    targets.push(SaveTarget::Paperless);
    p.set_targets(targets);
    r.core.save_profile(p).unwrap();
}

#[tokio::test]
async fn two_folders_and_paperless_get_the_same_pdf() {
    let mock = Mock::start(paperless_like);
    let r = setup("two-folders").await;
    to_folders_and_paperless(&r, &mock.url, &["nas", "lokal"]);
    let order = scan(&r).await;
    let saved = r.core.save_pdf(&order, Some("Strom")).await.unwrap();
    let nas = r.dir.join("nas").join("Strom.pdf");
    let lokal = r.dir.join("lokal").join("Strom.pdf");
    assert_eq!(saved.path, Some(nas.clone()));
    assert_eq!(saved.copies, vec![lokal.clone()]);
    assert_eq!(saved.paperless_task.as_deref(), Some(TASK));
    assert!(saved.target_errors.is_empty() && saved.paperless_error.is_none());
    // the same bytes in both folders and in the upload
    let pdf = std::fs::read(&nas).unwrap();
    assert_eq!(std::fs::read(&lokal).unwrap(), pdf);
    let reqs = mock.requests();
    let uploads: Vec<&Request> = reqs.iter().filter(|q| q.method == "POST").collect();
    assert_eq!(uploads.len(), 1, "sent once");
    assert!(contains(&uploads[0].body, &pdf));
    // listed once, with both files
    let recent = r.core.recent();
    assert_eq!(recent.len(), 1);
    assert_eq!(recent[0].entry.files, vec![nas]);
    assert_eq!(recent[0].entry.copies, vec![lokal]);
    assert_eq!(recent[0].entry.destination, Destination::Both);
    assert_eq!(recent[0].entry.paperless_task.as_deref(), Some(TASK));
    assert_no_secrets(&r, &mock.url);
    let _ = std::fs::remove_dir_all(&r.dir);
}

#[tokio::test]
async fn a_folder_that_is_gone_does_not_stop_paperless_or_the_other_folder() {
    let mock = Mock::start(paperless_like);
    let r = setup("folder-gone").await;
    to_folders_and_paperless(&r, &mock.url, &["nas", "lokal"]);
    // the NAS is gone: a file is in the way of its folder
    std::fs::write(r.dir.join("nas"), b"x").unwrap();
    let order = scan(&r).await;
    let saved = r.core.save_pdf(&order, Some("Strom")).await.unwrap();
    assert_eq!(saved.path, Some(r.dir.join("lokal").join("Strom.pdf")));
    assert_eq!(saved.paperless_task.as_deref(), Some(TASK));
    assert_eq!(saved.target_errors.len(), 1);
    let note = saved.note().unwrap();
    assert!(note.contains("Nicht überall gespeichert"), "{note}");
    assert!(
        note.contains(&r.dir.join("nas").display().to_string()),
        "{note}"
    );
    assert!(note.contains(TASK), "{note}");
    // every folder gone: Paperless-ngx alone took it
    std::fs::write(r.dir.join("lokal-x"), b"x").unwrap();
    to_folders_and_paperless(&r, &mock.url, &["nas", "lokal-x"]);
    let saved = r.core.save_pdf(&order, Some("Strom 2")).await.unwrap();
    assert_eq!(saved.path, None);
    assert_eq!(saved.paperless_task.as_deref(), Some(TASK));
    assert_eq!(saved.target_errors.len(), 2);
    let _ = std::fs::remove_dir_all(&r.dir);
}

#[tokio::test]
async fn nothing_taking_the_pdf_keeps_the_pages() {
    let r = setup("nothing-took-it").await;
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    to_folders_and_paperless(&r, &format!("http://127.0.0.1:{port}"), &["nas"]);
    std::fs::write(r.dir.join("nas"), b"x").unwrap();
    let order = scan(&r).await;
    let e = r.core.save_pdf(&order, Some("Weg")).await.unwrap_err();
    assert!(e.contains("Nicht an Paperless gesendet"), "{e}");
    assert!(e.contains(&r.dir.join("nas").display().to_string()), "{e}");
    assert_eq!(r.core.held_pages(), 2);
    assert!(r.core.recent().is_empty());
    let _ = std::fs::remove_dir_all(&r.dir);
}

/// Sends to a server that fails as `reply` says; the PDF must land in the folder and the
/// reason must be told.
async fn failing(name: &str, url: Option<&str>, reply: fn(&Request) -> Reply, want: &str) {
    let mock = Mock::start(reply);
    let url = url.map_or_else(|| mock.url.clone(), str::to_owned);
    let r = setup(name).await;
    to_paperless(&r, &url, Destination::Paperless);
    let order = scan(&r).await;
    let saved = r.core.save_pdf(&order, Some("Beleg")).await.unwrap();
    assert_eq!(
        saved.path,
        Some(r.dir.join("out").join("Beleg.pdf")),
        "{name}: kept in the folder"
    );
    assert!(saved.paperless_task.is_none());
    let reason = saved.paperless_error.clone().unwrap();
    assert!(reason.contains(want), "{name}: {reason}");
    let note = saved.note().unwrap();
    assert!(note.contains("Das PDF liegt im Ordner"), "{note}");
    assert!(!note.contains(TOKEN) && !reason.contains(&url), "{note}");
    assert_eq!(
        r.core.held_pages(),
        2,
        "the pages stay until the window lets them go"
    );
    assert_no_secrets(&r, &url);
    let _ = std::fs::remove_dir_all(&r.dir);
}

#[tokio::test]
async fn a_refused_token_keeps_the_pdf_in_the_folder() {
    failing(
        "401",
        None,
        |_| Reply::Json(401, Vec::new(), r#"{"detail":"Invalid token."}"#.into()),
        "nimmt den API-Token nicht an",
    )
    .await;
}

#[tokio::test]
async fn a_server_error_keeps_the_pdf_in_the_folder() {
    failing(
        "500",
        None,
        |q| {
            if q.method == "POST" {
                Reply::Json(500, Vec::new(), "{}".into())
            } else {
                paperless_like(q)
            }
        },
        "meldet einen Fehler (500)",
    )
    .await;
}

#[tokio::test]
async fn no_answer_in_time_keeps_the_pdf_in_the_folder() {
    failing("timeout", None, |_| Reply::Hang, "nicht rechtzeitig").await;
}

#[tokio::test]
async fn no_server_keeps_the_pdf_in_the_folder() {
    // a port nobody listens on: bound once, then given up
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let url = format!("http://127.0.0.1:{port}");
    failing("refused", Some(&url), paperless_like, "nicht erreichbar").await;
}

#[tokio::test]
async fn a_host_that_does_not_exist_keeps_the_pdf_in_the_folder() {
    // `.invalid` never resolves (RFC 2606)
    failing(
        "nohost",
        Some("http://paperless.invalid"),
        paperless_like,
        "nicht erreichbar",
    )
    .await;
}

#[tokio::test]
async fn https_to_a_plain_http_server_is_an_error_not_a_downgrade() {
    let mock = Mock::start(paperless_like);
    let https = mock.url.replace("http://", "https://");
    let server = Server::new(&https, TOKEN, Duration::from_secs(2)).unwrap();
    let e = server.check().await.unwrap_err();
    assert!(
        matches!(
            e,
            paperless::Error::Connect(_) | paperless::Error::Other(_) | paperless::Error::Timeout
        ),
        "{e:?}"
    );
    assert!(
        mock.requests().is_empty(),
        "nothing readable reached the server"
    );
}

#[tokio::test]
async fn without_folder_and_paperless_the_pages_stay() {
    let r = setup("nowhere").await;
    // the folder is blocked by a file, and nobody listens
    let blocked = r.dir.join("blocker");
    std::fs::write(&blocked, b"x").unwrap();
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let p = to_paperless(
        &r,
        &format!("http://127.0.0.1:{port}"),
        Destination::Paperless,
    );
    let p = Profile {
        folder: blocked.join("out"),
        ..p
    };
    r.core.save_profile(p).unwrap();
    let order = scan(&r).await;
    let e = r.core.save_pdf(&order, Some("Weg")).await.unwrap_err();
    assert!(e.contains("Nicht an Paperless gesendet"), "{e}");
    assert!(e.contains("Auch im Ordner ging es nicht"), "{e}");
    assert_eq!(r.core.held_pages(), 2);
    let _ = std::fs::remove_dir_all(&r.dir);
}

#[tokio::test]
async fn the_connection_check_tells_ok_or_why() {
    let mock = Mock::start(paperless_like);
    let r = setup("check").await;
    let id = r.core.settings().profile.clone();
    let ok = r
        .core
        .check_paperless(&mock.url, Some(TOKEN), &id)
        .await
        .unwrap();
    assert_eq!(ok, "Verbindung klappt (Paperless-ngx 3.6.2).");
    let wrong = r
        .core
        .check_paperless(&mock.url, Some("falsch-falsch-falsch"), &id)
        .await
        .unwrap_err();
    assert!(wrong.contains("nimmt den API-Token nicht an"), "{wrong}");
    // without a token given: the stored one; without a stored one: says so
    let none = r
        .core
        .check_paperless(&mock.url, None, &id)
        .await
        .unwrap_err();
    assert!(none.contains("kein API-Token"), "{none}");
    to_paperless(&r, &mock.url, Destination::Paperless);
    assert!(
        r.core
            .check_paperless(&mock.url, Some(" "), &id)
            .await
            .is_ok()
    );
    // not Paperless-ngx at all
    let other = Mock::start(|_| json(r#"{"hello":"world"}"#));
    let e = r
        .core
        .check_paperless(&other.url, Some(TOKEN), &id)
        .await
        .unwrap_err();
    assert!(e.contains("nicht von Paperless"), "{e}");
    // should the token or the address ever reach a log line, they are blanked there
    r.core
        .log()
        .warn(format!("debug: token {TOKEN} for {}", mock.url));
    assert_no_secrets(&r, &mock.url);
    let _ = std::fs::remove_dir_all(&r.dir);
}

/// Paperless-ngx 3 refuses its UI settings to a user who may only add documents: the check
/// asks for the user's profile then, and the upload leaves out the names it may not look up
/// instead of failing.
#[tokio::test]
async fn a_user_who_may_only_add_documents_passes_the_check_and_uploads() {
    let mock = Mock::start(add_documents_only);
    let r = setup("add-only").await;
    let id = r.core.settings().profile.clone();
    let ok = r
        .core
        .check_paperless(&mock.url, Some(TOKEN), &id)
        .await
        .unwrap();
    assert_eq!(ok, "Verbindung klappt (Paperless-ngx 3.6.2).");
    let wrong = r
        .core
        .check_paperless(&mock.url, Some("falsch-falsch-falsch"), &id)
        .await
        .unwrap_err();
    assert!(wrong.contains("nimmt den API-Token nicht an"), "{wrong}");

    to_paperless(&r, &mock.url, Destination::Both);
    let order = scan(&r).await;
    let saved = r.core.save_pdf(&order, Some("Strom März")).await.unwrap();
    assert_eq!(saved.paperless_error, None, "{saved:?}");
    assert_eq!(saved.paperless_task.as_deref(), Some(TASK));
    assert!(saved.paperless_missing.is_empty(), "{saved:?}");
    assert_eq!(
        saved.paperless_not_allowed,
        ["Stadtwerke", "Brief", "Rechnung", "steuer"]
    );
    let note = saved.note().unwrap();
    assert!(
        note.contains(TASK) && note.contains("Stadtwerke, Brief, Rechnung, steuer"),
        "{note}"
    );
    assert!(
        note.contains("anzusehen"),
        "says which right is missing: {note}"
    );
    assert_eq!(pdfs_in(&r.dir.join("out")), ["Strom März.pdf"]);
    let reqs = mock.requests();
    let upload = reqs.iter().find(|q| q.method == "POST").expect("an upload");
    assert!(contains(
        &upload.body,
        b"name=\"title\"\r\n\r\nStrom M\xc3\xa4rz\r\n"
    ));
    for field in ["correspondent", "document_type", "tags"] {
        assert!(
            !contains(&upload.body, format!("name=\"{field}\"").as_bytes()),
            "{field} is left out"
        );
    }
    assert!(
        r.core
            .log()
            .lines()
            .iter()
            .any(|l| l.contains("4 names not allowed to look up")),
        "{:?}",
        r.core.log().lines()
    );
    assert_no_secrets(&r, &mock.url);
    let _ = std::fs::remove_dir_all(&r.dir);
}

#[tokio::test]
async fn the_token_lives_in_the_credential_store_and_goes_with_the_destination() {
    let r = setup("store").await;
    let active = r.core.settings().active().unwrap().clone();
    let paperless = Profile {
        destination: Destination::Paperless,
        paperless_url: "https://paperless.example".into(),
        ..active.clone()
    };
    // a profile that sends needs a token and a readable address
    let e = r
        .core
        .save_profile_secrets(paperless.clone(), None, None)
        .unwrap_err();
    assert!(e.contains("API-Token"), "{e}");
    let e = r
        .core
        .save_profile_secrets(
            Profile {
                paperless_url: "ftp://paperless.example".into(),
                ..paperless.clone()
            },
            None,
            Some(TOKEN),
        )
        .unwrap_err();
    assert!(e.contains("https://"), "{e}");
    // Paperless-ngx cannot read a PDF with a password
    let e = r
        .core
        .save_profile_secrets(
            Profile {
                pdf_protection: PdfProtection::Password,
                ..paperless.clone()
            },
            Some("geheim"),
            Some(TOKEN),
        )
        .unwrap_err();
    assert!(e.contains("Passwort nicht lesen"), "{e}");
    r.core
        .save_profile_secrets(paperless.clone(), None, Some(TOKEN))
        .unwrap();
    assert_eq!(
        r.store.ids_of(Kind::PaperlessToken),
        std::slice::from_ref(&active.id)
    );
    assert_eq!(
        r.store.get(Kind::PaperlessToken, &active.id),
        Ok(Some(TOKEN.into()))
    );
    assert!(r.core.has_paperless_token(&active.id).unwrap());
    // saved again without a token: the stored one stays
    r.core
        .save_profile_secrets(paperless.clone(), None, None)
        .unwrap();
    assert!(r.core.has_paperless_token(&active.id).unwrap());
    let settings = std::fs::read_to_string(r.dir.join("settings.json")).unwrap();
    assert!(!settings.contains(TOKEN));
    assert!(settings.contains("\"destination\": \"paperless\""));
    // a JPEG profile keeps it (only PDFs are sent), back to the folder removes it
    r.core
        .save_profile(Profile {
            format: Format::Jpeg,
            ..paperless.clone()
        })
        .unwrap();
    assert!(r.core.has_paperless_token(&active.id).unwrap());
    r.core.save_profile(active.clone()).unwrap();
    assert!(r.store.ids_of(Kind::PaperlessToken).is_empty());
    let _ = std::fs::remove_dir_all(&r.dir);
}

#[tokio::test]
async fn jpeg_profiles_save_into_the_folder_even_when_set_to_paperless() {
    let mock = Mock::start(paperless_like);
    let r = setup("jpeg").await;
    let p = to_paperless(&r, &mock.url, Destination::Paperless);
    r.core
        .save_profile(Profile {
            format: Format::Jpeg,
            ..p
        })
        .unwrap();
    let order = scan(&r).await;
    let saved = r.core.save_pdf(&order, Some("Bild")).await.unwrap();
    assert!(saved.path.is_some() && saved.paperless_task.is_none());
    assert!(mock.requests().is_empty());
    let _ = std::fs::remove_dir_all(&r.dir);
}

#[tokio::test]
async fn a_button_scan_saved_with_its_profile_goes_to_paperless_too() {
    // "save right away" saves with the scan's profile (save_as), not the active one
    let mock = Mock::start(paperless_like);
    let r = setup("button").await;
    let p = to_paperless(&r, &mock.url, Destination::Paperless);
    let other = r.core.settings().profiles[1].id.clone();
    r.core.select_profile(&other).unwrap();
    let order = scan(&r).await;
    let saved = r.core.save_as(&order, None, &p).await.unwrap();
    assert_eq!(saved.paperless_task.as_deref(), Some(TASK));
    assert!(saved.path.is_none());
    let _ = std::fs::remove_dir_all(&r.dir);
}

#[tokio::test]
async fn settings_with_paperless_values_load_value_by_value() {
    let dir = temp("settings");
    std::fs::write(
        dir.join("settings.json"),
        r#"{"profile": "p1", "profiles": [
            {"id": "p1", "name": "Post", "destination": "both",
             "paperless_url": "https://paperless.example", "paperless_tags": ["Post", "Eingang"]},
            {"id": "p2", "name": "Alt"},
            {"id": "p3", "name": "Neu", "destination": "s3", "paperless_tags": "kaputt", "dpi": 600}
        ]}"#,
    )
    .unwrap();
    let s = lectoscan_app::settings::Settings::load(&dir);
    let d: Vec<Destination> = s.profiles.iter().map(|p| p.destination).collect();
    assert_eq!(
        d,
        [Destination::Both, Destination::Folder, Destination::Folder]
    );
    assert_eq!(s.profiles[0].paperless_url, "https://paperless.example");
    assert_eq!(s.profiles[0].paperless_tags, ["Post", "Eingang"]);
    assert!(s.profiles[2].paperless_tags.is_empty());
    assert_eq!(
        s.profiles[2].dpi, 600,
        "an unknown choice costs only itself"
    );
    // what a newer version wrote stays in the file
    s.save(&dir).unwrap();
    let v: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("settings.json")).unwrap()).unwrap();
    assert_eq!(v["profiles"][2]["destination"], "s3");
    assert_eq!(v["profiles"][2]["paperless_tags"], "kaputt");
    assert_eq!(v["profiles"][1]["destination"], "folder");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Certificates the system does not trust are errors, never accepted. Needs the internet
/// (badssl.com's test hosts): `cargo test -p lectoscan-app --test paperless -- --ignored`.
#[tokio::test]
#[ignore]
async fn untrusted_certificates_are_errors() {
    for host in [
        "https://self-signed.badssl.com",
        "https://expired.badssl.com",
        "https://wrong.host.badssl.com",
    ] {
        let server = Server::new(host, TOKEN, Duration::from_secs(20)).unwrap();
        // the test hosts do not always answer at once
        let mut e = server.check().await.unwrap_err();
        for _ in 0..3 {
            if !matches!(e, paperless::Error::Connect(_) | paperless::Error::Timeout) {
                break;
            }
            e = server.check().await.unwrap_err();
        }
        assert!(
            matches!(e, paperless::Error::Certificate(_)),
            "{host}: {e:?}"
        );
        set_language(Lang::De);
        let text = paperless::error_message(&e);
        assert!(text.contains("Zertifikat"), "{text}");
        eprintln!("{host}: {text}");
    }
}

/// End to end against a real Paperless-ngx (a throwaway one, e.g. in Docker):
/// `LECTOSCAN_PAPERLESS_URL=http://127.0.0.1:8000 LECTOSCAN_PAPERLESS_TOKEN=<token> cargo test -p
/// lectoscan-app --test paperless -- --ignored real_paperless`. Creates the correspondent
/// "Musterwerke GmbH" and the tag "Rechnung" there if missing, scans two made-up pages with the
/// test scanner, sends them dated 2026-11-03 and waits until Paperless-ngx has consumed the
/// document.
#[tokio::test]
#[ignore]
async fn real_paperless_consumes_the_upload() {
    let url = std::env::var("LECTOSCAN_PAPERLESS_URL").expect("LECTOSCAN_PAPERLESS_URL");
    let token = std::env::var("LECTOSCAN_PAPERLESS_TOKEN").expect("LECTOSCAN_PAPERLESS_TOKEN");
    let base = paperless::base_url(&url).unwrap();
    // a server installs rustls' crypto, which every reqwest client needs
    Server::new(&url, &token, Duration::from_secs(20)).unwrap();
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let auth = format!("Token {token}");
    let api = |path: &str| base.join(path).unwrap();
    let get = |path: String| {
        let req = http.get(api(&path)).header("Authorization", &auth);
        async move {
            let bytes = req.send().await.unwrap().bytes().await.unwrap();
            serde_json::from_slice::<serde_json::Value>(&bytes).unwrap()
        }
    };
    for (endpoint, name) in [("correspondents", "Musterwerke GmbH"), ("tags", "Rechnung")] {
        // answers 400 when it exists already
        let _ = http
            .post(api(&format!("api/{endpoint}/")))
            .header("Authorization", &auth)
            .header("Content-Type", "application/json")
            .body(format!(r#"{{"name":"{name}"}}"#))
            .send()
            .await
            .unwrap();
    }

    let r = setup("real").await;
    let id = r.core.settings().profile.clone();
    let ok = r
        .core
        .check_paperless(&url, Some(&token), &id)
        .await
        .unwrap();
    eprintln!("check: {ok}");
    let active = r.core.settings().active().unwrap().clone();
    r.core
        .save_profile_secrets(
            Profile {
                destination: Destination::Paperless,
                paperless_url: url.clone(),
                paperless_correspondent: "musterwerke gmbh".into(),
                paperless_tags: vec!["Rechnung".into(), "Gibt es nicht".into()],
                ..active
            },
            None,
            Some(&token),
        )
        .unwrap();
    let order = scan(&r).await;
    // the letter's date, as if read from it
    let ids: Vec<u64> = order.iter().map(|(id, _)| *id).collect();
    let mut values = std::collections::BTreeMap::new();
    values.insert("date".to_owned(), "3.11.2026".to_owned());
    r.core.review_set(None, &ids, &values).unwrap();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let title = format!("Lectoscan Test März {nanos}");
    let saved = r.core.save_pdf(&order, Some(&title)).await.unwrap();
    eprintln!("{saved:?}");
    assert!(saved.path.is_none(), "{saved:?}");
    assert_eq!(saved.paperless_missing, ["Gibt es nicht"]);
    let task = saved.paperless_task.unwrap();

    // wait for the consumer
    let mut doc = None;
    for _ in 0..180 {
        // a list in Paperless-ngx 2, a page of results in 3
        let t = get(format!("api/tasks/?task_id={task}")).await;
        let t = if t.is_array() {
            t[0].clone()
        } else {
            t["results"][0].clone()
        };
        match t["status"].as_str().map(str::to_ascii_uppercase).as_deref() {
            Some("SUCCESS") => {
                // `related_document` in Paperless-ngx 2, `related_document_ids` in 3
                let id = &t["related_document"];
                doc = id
                    .as_str()
                    .map(str::to_owned)
                    .or_else(|| id.as_u64().map(|n| n.to_string()))
                    .or_else(|| t["related_document_ids"][0].as_u64().map(|n| n.to_string()));
                break;
            }
            Some("FAILURE") => panic!("Paperless-ngx did not consume it: {t}"),
            _ => tokio::time::sleep(Duration::from_secs(1)).await,
        }
    }
    let doc = doc.expect("consumed within three minutes");
    let d = get(format!("api/documents/{doc}/")).await;
    eprintln!("document {doc}: {d}");
    assert_eq!(d["title"], title.as_str());
    assert!(
        d["created"].as_str().unwrap().starts_with("2026-11-03"),
        "created on the letter's date: {d}"
    );
    let corr = get("api/correspondents/?name__iexact=Musterwerke%20GmbH".into()).await;
    assert_eq!(d["correspondent"], corr["results"][0]["id"]);
    let tag = get("api/tags/?name__iexact=Rechnung".into()).await;
    assert!(
        d["tags"]
            .as_array()
            .unwrap()
            .contains(&tag["results"][0]["id"]),
        "{d}"
    );
    assert!(d["page_count"] == 2 || d["page_count"].is_null(), "{d}");
    let _ = std::fs::remove_dir_all(&r.dir);
}
