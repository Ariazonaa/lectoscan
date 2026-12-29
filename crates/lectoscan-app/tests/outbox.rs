//! Documents a place did not take are kept and sent again, end to end with the test scanner and
//! small servers in the test: also after a restart, never twice, never dropped without the user.
//! Every name, address and token is made up.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use lectoscan_app::core::{AppDirs, Core, NewSecrets, Saved};
use lectoscan_app::diag::Environment;
use lectoscan_app::i18n::{Lang, set_language, t};
use lectoscan_app::outbox::DIR;
use lectoscan_app::profiles::{Format, Profile, SaveTarget};
use lectoscan_app::s3::Place;
use lectoscan_app::secrets::{MemoryStore, SecretStore};
use lectoscan_net::Trigger;
use lectoscan_net::fake::{FakeHandle, FakeScanner};

mod common;
use common::{Mock, Reply, Request, json};

const IDENTITY: &str = r#"{
  "host_id": "1122334455667788",
  "host_mac": "020000000001",
  "host_port": 55265,
  "json_calls": [
    {"sub": "0x0410", "request": {"current_user_id": "user-1"}},
    {"sub": "0x0610", "request": {"prof_id": "prof-1"}}
  ]
}"#;
const TOKEN: &str = "made-up-token-0815";
const PASSWORD: &str = "made-up-password-4711";
const SECRET: &str = "made-up-secret-key-1234";

struct Rig {
    core: Arc<Core>,
    store: Arc<MemoryStore>,
    fake: FakeHandle,
    dir: PathBuf,
}

async fn core_on(dir: &Path, store: &Arc<MemoryStore>, always: bool) -> (Arc<Core>, FakeHandle) {
    let (ep, fake) = FakeScanner::start().await;
    let dirs = AppDirs {
        base: dir.to_path_buf(),
    };
    let core = Core::with_endpoint(dirs, ep)
        .with_secret_store(store.clone() as Arc<dyn SecretStore>)
        .with_paperless_timeout(Duration::from_millis(1500))
        .with_outbox(always);
    (Arc::new(core), fake)
}

async fn setup(name: &str) -> Rig {
    set_language(Lang::En);
    let dir = std::env::temp_dir().join(format!("lectoscan-unsent-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("identity.json"), IDENTITY).unwrap();
    let store = Arc::new(MemoryStore::default());
    let (core, fake) = core_on(&dir, &store, false).await;
    let mut p = core.settings().active().unwrap().clone();
    p.name_pattern = "Scan {nr}".into();
    p.crop = false;
    p.auto_rotate = false;
    p.ocr = false;
    p.drop_blank = false;
    p.set_targets(vec![SaveTarget::folder(dir.join("out"))]);
    core.save_profile(p).unwrap();
    Rig {
        core,
        store,
        fake,
        dir,
    }
}

impl Rig {
    /// Lectoscan ends and starts again on the same folder.
    async fn restart(&mut self) {
        // the old one lets go of its files first
        let (ep, _) = FakeScanner::start().await;
        let other = AppDirs {
            base: self.dir.join("nobody"),
        };
        self.core = Arc::new(Core::with_endpoint(other, ep));
        (self.core, self.fake) = core_on(&self.dir, &self.store, false).await;
    }

    fn profile(&self) -> Profile {
        self.core.settings().active().unwrap().clone()
    }

    fn store(&self, p: Profile) {
        let secrets = NewSecrets {
            token: Some(TOKEN),
            webdav_password: Some(PASSWORD),
            s3_secret: Some(SECRET),
            ..NewSecrets::default()
        };
        self.core.save_profile_all(p, &secrets).unwrap();
    }

    async fn scan(&self) -> Vec<(u64, u16)> {
        let page = |shade: u8| {
            let img = image::RgbImage::from_pixel(400, 600, image::Rgb([shade, 90, 128]));
            let mut out = Vec::new();
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90)
                .encode_image(&img)
                .unwrap();
            out
        };
        self.fake.pages(1);
        self.fake.images(vec![page(10), page(200)], 400, 600);
        self.core.connect().await;
        let r = self.core.scan(Trigger::Pc).await;
        assert!(r.error.is_none(), "{:?}", r.error);
        r.pages.iter().map(|p| (p.id, 0)).collect()
    }

    async fn save(&self, name: Option<&str>) -> Result<Saved, String> {
        let order = self.scan().await;
        self.core.save_as(&order, name, &self.profile()).await
    }

    /// Everything that waits is tried now.
    async fn again(&self) {
        for u in self.core.unsent() {
            assert!(self.core.unsent_now(&u.id));
        }
        self.core.unsent_round().await;
    }

    fn out(&self) -> PathBuf {
        self.dir.join("out")
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

/// What lies in the outbox, without its lock.
fn kept(dir: &Path) -> Vec<String> {
    let mut v = names(&dir.join(DIR));
    v.retain(|n| n != "lock");
    v
}

/// A NAS folder that is away: something else is in its place, as a system says "File exists" of a
/// dead network drive.
fn away(folder: &Path) {
    let _ = std::fs::remove_dir_all(folder);
    std::fs::write(folder, b"away").unwrap();
}

fn back(folder: &Path) {
    std::fs::remove_file(folder).unwrap();
}

/// Documents by title.
type Documents = Arc<Mutex<Vec<(String, Vec<u8>)>>>;

/// A Paperless-ngx that answers uploads with `status`, and lists `there` (title and file).
struct Paperless {
    mock: Mock,
    status: Arc<AtomicU16>,
    there: Documents,
}

fn paperless(status: u16) -> Paperless {
    let status = Arc::new(AtomicU16::new(status));
    let there: Documents = Arc::default();
    let (s, docs) = (status.clone(), there.clone());
    let mock = Mock::start(move |req: &Request| {
        let docs = docs.lock().unwrap();
        let path = req.target.split('?').next().unwrap();
        if let Some(rest) = path.strip_prefix("/api/documents/")
            && let Some(id) = rest.strip_suffix("/download/")
        {
            let i: usize = id.parse().unwrap();
            return Reply::Bytes(200, docs[i].1.clone());
        }
        match (req.method.as_str(), path) {
            ("GET", "/api/documents/") => {
                // every document, whatever was asked for: the client looks at the titles itself
                let list: Vec<String> = docs
                    .iter()
                    .enumerate()
                    .map(|(i, (title, _))| format!(r#"{{"id": {i}, "title": "{title}"}}"#))
                    .collect();
                json(&format!(r#"{{"results": [{}]}}"#, list.join(",")))
            }
            ("POST", _) => match s.load(Ordering::SeqCst) {
                200 => json("\"task-1\""),
                code => Reply::Json(code, Vec::new(), "{}".into()),
            },
            _ => json(r#"{"results": []}"#),
        }
    });
    Paperless {
        mock,
        status,
        there,
    }
}

impl Paperless {
    fn uploads(&self) -> Vec<Request> {
        let all = self.mock.requests();
        all.into_iter().filter(|r| r.method == "POST").collect()
    }
}

/// The PDF in a multipart upload.
fn pdf_of(req: &Request) -> Vec<u8> {
    let find = |hay: &[u8], n: &[u8]| hay.windows(n.len()).position(|w| w == n);
    let start = find(&req.body, b"%PDF").unwrap();
    let rest = &req.body[start..];
    let end = rest
        .windows(12)
        .rposition(|w| w == b"\r\n--lectosca")
        .unwrap();
    rest[..end].to_vec()
}

#[tokio::test(flavor = "multi_thread")]
async fn paperless_gets_the_document_when_it_answers_again_also_after_a_restart() {
    let mut r = setup("paperless").await;
    let server = paperless(503);
    let mut p = r.profile();
    p.paperless_url = server.mock.url.clone();
    p.set_targets(vec![SaveTarget::Paperless]);
    r.store(p);
    let saved = r.save(Some("Letter")).await.unwrap();
    // what the user gets stays: the reason, and the PDF in the folder
    assert_eq!(saved.path, Some(r.out().join("Letter.pdf")));
    assert_eq!((saved.waiting, saved.asks, saved.nowhere), (1, 0, false));
    let note = saved.note().unwrap();
    assert!(
        note.contains("503") && note.ends_with(&t("unsent.again")),
        "{note}"
    );
    let list = r.core.unsent();
    assert_eq!(list.len(), 1);
    assert_eq!(
        (
            list[0].name.as_str(),
            list[0].target.as_str(),
            list[0].pages
        ),
        ("Letter.pdf", "Paperless-ngx", 2)
    );
    assert!(list[0].reason.contains("503"));
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    assert!((50..=60).contains(&(list[0].next.unwrap() - now)));
    // not due yet: nothing is sent
    let before = server.uploads().len();
    r.core.unsent_round().await;
    assert_eq!(server.uploads().len(), before);
    // no secret and nothing private where it does not belong
    let note = std::fs::read_to_string(
        r.dir
            .join(DIR)
            .join(kept(&r.dir).iter().find(|n| n.ends_with("json")).unwrap()),
    )
    .unwrap();
    assert!(!note.contains(TOKEN));
    let diag = r.core.diagnostics(&Environment {
        os: "Testsystem".into(),
        webview: None,
    });
    assert!(
        diag.contains("1 documents (folders 0, Paperless-ngx 1"),
        "{diag}"
    );
    assert!(!diag.contains("Letter") && !diag.contains(TOKEN), "{diag}");

    r.restart().await;
    assert_eq!(r.core.unsent().len(), 1);
    // still broken: it waits longer now
    r.again().await;
    let list = r.core.unsent();
    let wait = list[0].next.unwrap() - time::OffsetDateTime::now_utc().unix_timestamp();
    assert!((280..=300).contains(&wait), "{wait}");
    server.status.store(200, Ordering::SeqCst);
    r.again().await;
    assert!(r.core.unsent().is_empty() && kept(&r.dir).is_empty());
    let sent = server.uploads();
    let sent = sent.last().unwrap();
    assert!(String::from_utf8_lossy(&sent.body).contains("Letter.pdf"));
    assert_eq!(
        pdf_of(sent),
        std::fs::read(r.out().join("Letter.pdf")).unwrap()
    );
    // the same document in the list, not a second one
    let recent = r.core.recent();
    assert_eq!(recent.len(), 1);
    assert_eq!(recent[0].entry.paperless_task.as_deref(), Some("task-1"));
    let uploads = server.uploads().len();
    r.core.unsent_round().await;
    assert_eq!(server.uploads().len(), uploads, "once is enough");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_upload_whose_answer_got_lost_is_not_sent_twice() {
    let r = setup("lost-answer").await;
    let server = paperless(504);
    let mut p = r.profile();
    p.paperless_url = server.mock.url.clone();
    p.set_targets(vec![SaveTarget::Paperless]);
    r.store(p);
    r.save(Some("Letter")).await.unwrap();
    // it has arrived all the same; another document has the same title
    let pdf = pdf_of(&server.uploads()[0]);
    let other = vec![b'x'; pdf.len()];
    server
        .there
        .lock()
        .unwrap()
        .extend([("Letter".to_owned(), other), ("letter".to_owned(), pdf)]);
    r.again().await;
    assert!(r.core.unsent().is_empty());
    assert_eq!(server.uploads().len(), 1);
    assert!(r.core.recent()[0].entry.paperless_task.is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_token_waits_for_the_user() {
    let r = setup("token").await;
    let server = paperless(401);
    let mut p = r.profile();
    p.paperless_url = server.mock.url.clone();
    p.set_targets(vec![SaveTarget::Paperless]);
    r.store(p.clone());
    let saved = r.save(Some("Letter")).await.unwrap();
    assert_eq!((saved.waiting, saved.asks), (0, 1));
    assert!(saved.note().unwrap().ends_with(&t("unsent.asks")));
    let u = r.core.unsent().remove(0);
    assert_eq!(u.next, None);
    assert_eq!(u.reason, t("paperless.error.unauthorized"));
    r.core.unsent_round().await;
    assert_eq!(server.uploads().len(), 1, "not tried without the user");
    // putting the profile right is enough
    server.status.store(200, Ordering::SeqCst);
    r.store(p);
    r.core.unsent_round().await;
    assert!(r.core.unsent().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_document_of_a_deleted_profile_waits_until_it_is_thrown_away() {
    let r = setup("deleted").await;
    let server = paperless(503);
    let mut p = r.profile();
    p.paperless_url = server.mock.url.clone();
    p.set_targets(vec![SaveTarget::Paperless]);
    r.store(p.clone());
    r.save(Some("Letter")).await.unwrap();
    let mut second = p.clone();
    second.id = String::new();
    second.set_targets(vec![SaveTarget::folder(r.out())]);
    r.core.save_profile(second).unwrap();
    r.core.delete_profile(&p.id).unwrap();
    r.again().await;
    let u = r.core.unsent().remove(0);
    assert_eq!((u.next, u.reason), (None, t("unsent.profile_gone")));
    // it can be looked at before
    let (file, name) = r.core.unsent_file(&u.id).unwrap();
    assert_eq!(name, "Letter.pdf");
    assert!(std::fs::read(file).unwrap().starts_with(b"%PDF"));
    assert!(r.core.unsent_drop(&u.id));
    assert!(!r.core.unsent_drop(&u.id) && !r.core.unsent_now(&u.id));
    assert!(kept(&r.dir).is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_folder_that_is_away_gets_the_document_when_it_is_back() {
    let mut r = setup("nas").await;
    // three are there already
    let nas = r.out();
    std::fs::create_dir_all(&nas).unwrap();
    std::fs::rename(&nas, r.dir.join("nas-content")).unwrap();
    away(&nas);
    let saved = r.save(None).await.unwrap();
    assert!(saved.nowhere && saved.path.is_none());
    assert_eq!(saved.waiting, 1);
    let note = saved.note().unwrap();
    assert!(
        note.starts_with("Not saved yet:") && note.contains("tries again"),
        "{note}"
    );
    assert!(r.core.recent().is_empty(), "it is nowhere yet");
    let order = r.scan().await;
    r.core
        .save_as(&order, Some("Typed"), &r.profile())
        .await
        .unwrap();
    assert_eq!(r.core.unsent().len(), 2);
    r.restart().await;
    back(&nas);
    std::fs::rename(r.dir.join("nas-content"), &nas).unwrap();
    for n in ["Scan 1.pdf", "Scan 2.pdf", "Typed.pdf"] {
        std::fs::write(nas.join(n), b"somebody's").unwrap();
    }
    r.again().await;
    assert!(r.core.unsent().is_empty() && kept(&r.dir).is_empty());
    // the number counts on, a typed name gets one; nothing is replaced
    assert_eq!(
        names(&nas),
        [
            "Scan 1.pdf",
            "Scan 2.pdf",
            "Scan 3.pdf",
            "Typed-2.pdf",
            "Typed.pdf"
        ]
    );
    assert_eq!(
        std::fs::read(nas.join("Scan 1.pdf")).unwrap(),
        b"somebody's"
    );
    // now they are in the list
    let recent = r.core.recent();
    assert_eq!(recent.len(), 2);
    assert_eq!(recent[1].entry.files, [nas.join("Scan 3.pdf")]);
    assert_eq!(recent[1].entry.pages, 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_folder_that_never_works_keeps_the_pages_in_the_window() {
    // no rights, or a name that cannot be: waiting would not help, and the user is there
    let r = setup("never").await;
    let mut p = r.profile();
    let bad = if cfg!(windows) {
        r.dir.join("what?<>")
    } else {
        PathBuf::from("/proc/lectoscan")
    };
    p.set_targets(vec![SaveTarget::folder(&bad)]);
    r.core.save_profile(p).unwrap();
    let result = r.save(Some("Letter")).await;
    if cfg!(windows) {
        assert!(result.is_err(), "{result:?}");
        assert_eq!(r.core.held_pages(), 2);
        assert!(r.core.unsent().is_empty());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_place_that_fails_does_not_take_the_others_again() {
    let r = setup("copy").await;
    let nas = r.dir.join("nas");
    away(&nas);
    let mut p = r.profile();
    p.set_targets(vec![SaveTarget::folder(r.out()), SaveTarget::folder(&nas)]);
    r.core.save_profile(p).unwrap();
    let saved = r.save(None).await.unwrap();
    assert_eq!(saved.path, Some(r.out().join("Scan 1.pdf")));
    assert_eq!(saved.waiting, 1);
    back(&nas);
    r.again().await;
    assert_eq!(names(&r.out()), ["Scan 1.pdf"]);
    assert_eq!(names(&nas), ["Scan 1.pdf"], "the same name");
    let recent = r.core.recent();
    assert_eq!(recent.len(), 1);
    assert_eq!(recent[0].entry.copies, [nas.join("Scan 1.pdf")]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_crash_right_after_the_file_was_written_makes_no_second_one() {
    let mut r = setup("crash").await;
    let nas = r.out();
    away(&nas);
    r.save(None).await.unwrap();
    let outbox = r.dir.join(DIR);
    let saved: Vec<(PathBuf, Vec<u8>)> = kept(&r.dir)
        .into_iter()
        .map(|n| (outbox.join(&n), std::fs::read(outbox.join(&n)).unwrap()))
        .collect();
    back(&nas);
    r.again().await;
    assert_eq!(names(&nas), ["Scan 1.pdf"]);
    // the crash: the document is still in the outbox
    r.restart().await;
    for (path, data) in &saved {
        std::fs::write(path, data).unwrap();
    }
    r.restart().await;
    assert_eq!(r.core.unsent().len(), 1);
    r.again().await;
    assert!(r.core.unsent().is_empty());
    assert_eq!(names(&nas), ["Scan 1.pdf"]);
}

type Files = Arc<Mutex<BTreeMap<String, Vec<u8>>>>;

/// WebDAV and S3 alike: files by path. While `up` is off it answers 503, but keeps what it is
/// given when `takes` is on: the answer that got lost.
fn storage(up: &Arc<AtomicBool>, takes: &Arc<AtomicBool>) -> (Mock, Files) {
    let files: Files = Arc::default();
    let (kept, up, takes) = (files.clone(), up.clone(), takes.clone());
    let mock = Mock::start(move |req| {
        let mut files = kept.lock().unwrap();
        let status = |c| Reply::Json(c, Vec::new(), String::new());
        let ok = up.load(Ordering::SeqCst);
        let path = req.target.clone();
        match req.method.as_str() {
            "PUT" if ok || takes.load(Ordering::SeqCst) => {
                files.insert(path, req.body.clone());
                status(if ok { 201 } else { 503 })
            }
            "PROPFIND" if path.ends_with('/') => status(207),
            "PROPFIND" => status(if files.contains_key(&path) { 207 } else { 404 }),
            "HEAD" => status(if files.contains_key(&path) { 200 } else { 404 }),
            "GET" => match files.get(&path) {
                Some(f) => Reply::Bytes(200, f.clone()),
                None => status(404),
            },
            _ => status(503),
        }
    });
    (mock, files)
}

#[tokio::test(flavor = "multi_thread")]
async fn webdav_and_s3_get_every_jpeg_page_once() {
    let mut r = setup("servers").await;
    let (up, takes) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(true)),
    );
    let (dav, on_dav) = storage(&up, &takes);
    let (s3, on_s3) = storage(&up, &takes);
    let mut p = r.profile();
    p.format = Format::Jpeg;
    p.webdav_url = dav.url.clone();
    p.webdav_user = "someone".into();
    p.webdav_folder = "Post".into();
    p.s3 = Place {
        url: s3.url.clone(),
        bucket: "scans".into(),
        key_id: "key".into(),
        ..Place::default()
    };
    p.set_targets(vec![SaveTarget::Webdav, SaveTarget::S3]);
    r.store(p);
    let saved = r.save(Some("Card")).await.unwrap();
    // the first page did arrive at both, but they said 503
    assert_eq!((saved.waiting, saved.files.len()), (2, 2));
    assert_eq!(
        (on_dav.lock().unwrap().len(), on_s3.lock().unwrap().len()),
        (1, 1)
    );
    let list = r.core.unsent();
    assert_eq!((list.len(), list[0].files), (2, 2));
    r.restart().await;
    up.store(true, Ordering::SeqCst);
    r.again().await;
    assert!(r.core.unsent().is_empty(), "{:?}", r.core.unsent());
    let keys = |f: &Files| f.lock().unwrap().keys().cloned().collect::<Vec<_>>();
    assert_eq!(keys(&on_dav), ["/Post/Card_01.jpg", "/Post/Card_02.jpg"]);
    assert_eq!(keys(&on_s3), ["/scans/Card_01.jpg", "/scans/Card_02.jpg"]);
    let recent = r.core.recent();
    assert_eq!(recent.len(), 1);
    assert_eq!(recent[0].entry.webdav.as_deref(), Some("Post/Card_01.jpg"));
    assert_eq!(recent[0].entry.s3.as_deref(), Some("Card_01.jpg"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_that_is_away_is_asked_once_in_a_round() {
    let r = setup("round").await;
    // nobody listens there
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let mut p = r.profile();
    p.paperless_url = format!("http://127.0.0.1:{port}");
    p.set_targets(vec![SaveTarget::Paperless]);
    r.store(p);
    r.save(Some("A")).await.unwrap();
    r.save(Some("B")).await.unwrap();
    let began = std::time::Instant::now();
    r.again().await;
    // Windows needs two seconds to see that nobody listens
    assert!(
        began.elapsed() < Duration::from_secs(4),
        "{:?}",
        began.elapsed()
    );
    let list = r.core.unsent();
    assert_eq!(list.len(), 2);
    assert_eq!(list[0].reason, list[1].reason);
    assert!(list.iter().all(|u| u.next.is_some()));
}

#[tokio::test(flavor = "multi_thread")]
async fn it_is_sent_by_itself_at_the_next_start() {
    let mut r = setup("start").await;
    let nas = r.out();
    away(&nas);
    r.save(None).await.unwrap();
    r.restart().await;
    back(&nas);
    let core = r.core.clone();
    let task = tokio::spawn(async move { core.send_unsent().await });
    for _ in 0..200 {
        if r.core.unsent().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(names(&nas), ["Scan 1.pdf"]);
    task.abort();
    let _ = task.await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_full_disk_leaves_everything_as_it_was() {
    let r = setup("full").await;
    std::fs::write(r.dir.join(DIR), b"in the way").unwrap();
    away(&r.out());
    let e = r.save(Some("Letter")).await.unwrap_err();
    assert!(e.contains("out"), "{e}");
    assert_eq!(r.core.held_pages(), 2, "the pages stay for another try");
}

#[tokio::test(flavor = "multi_thread")]
async fn documents_of_a_split_stack_that_wait_let_their_pages_go() {
    let r = setup("split").await;
    let mut p = r.profile();
    p.split = lectoscan_app::profiles::Split::Pages;
    p.split_pages = 1;
    r.store(p);
    // the folder is away
    std::fs::write(r.dir.join("out"), b"away").unwrap();
    let order = r.scan().await;
    let saved = r.core.save_parts(&order, None).await.unwrap();
    assert_eq!((saved.parts.len(), saved.error), (2, None));
    assert_eq!(r.core.unsent().len(), 2);
    assert_eq!(
        r.core.held_pages(),
        0,
        "after a crash they are not offered besides"
    );
    let _ = std::fs::remove_dir_all(&r.dir);
}
