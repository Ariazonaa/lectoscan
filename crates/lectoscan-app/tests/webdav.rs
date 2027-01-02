//! A WebDAV server as a destination, against a small server in the test that keeps files and
//! folders in memory: uploads with folders made on the way, no file ever replaced, clear errors,
//! and the scan kept in the folder when uploading fails.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use lectoscan_app::core::{AppDirs, Core, NewSecrets, Saved};
use lectoscan_app::diag::Environment;
use lectoscan_app::i18n::{Lang, set_language};
use lectoscan_app::profiles::{Format, Profile, SaveTarget};
use lectoscan_app::secrets::{Kind, MemoryStore, SecretStore};
use lectoscan_app::webdav::{self, Error, Server};
use lectoscan_net::Trigger;
use lectoscan_net::fake::{FakeHandle, FakeScanner};

mod common;
use common::{Mock, Reply, Request};

const USER: &str = "lecto";
/// Made up for the tests.
const PASSWORD: &str = "app-Passwort-3f7K";
/// `lecto:app-Passwort-3f7K`
const BASIC: &str = "Basic bGVjdG86YXBwLVBhc3N3b3J0LTNmN0s=";
const ROOT: &str = "/remote.php/dav/files/lecto";

type Files = Arc<Mutex<BTreeMap<String, Vec<u8>>>>;

fn status(code: u16) -> Reply {
    Reply::Json(code, Vec::new(), String::new())
}

/// A WebDAV server that knows one user; a folder is an entry ending in `/`.
fn dav() -> (Mock, Files) {
    let files: Files = Arc::default();
    files.lock().unwrap().insert(format!("{ROOT}/"), Vec::new());
    let kept = files.clone();
    let mock = Mock::start(move |req| answer(req, &kept));
    (mock, files)
}

fn answer(req: &Request, files: &Files) -> Reply {
    if req.header("authorization") != Some(BASIC) {
        return status(401);
    }
    let mut files = files.lock().unwrap();
    let path = req.target.clone();
    let folder = format!("{}/", path.trim_end_matches('/'));
    let parent = |p: &str| {
        let p = p.trim_end_matches('/');
        p[..=p.rfind('/').unwrap()].to_owned()
    };
    match req.method.as_str() {
        "PROPFIND" if files.contains_key(&path) || files.contains_key(&folder) => status(207),
        "PROPFIND" => status(404),
        "MKCOL" if files.contains_key(&folder) => status(405),
        "MKCOL" if !files.contains_key(&parent(&folder)) => status(409),
        "MKCOL" => {
            files.insert(folder, Vec::new());
            status(201)
        }
        "PUT" if !files.contains_key(&parent(&path)) => status(409),
        "PUT" if req.header("if-none-match") == Some("*") && files.contains_key(&path) => {
            status(412)
        }
        "PUT" => {
            files.insert(path, req.body.clone());
            status(201)
        }
        _ => status(405),
    }
}

fn server(url: &str) -> Server {
    Server::new(url, USER, PASSWORD, Duration::from_secs(5)).unwrap()
}

fn parts(folder: &str) -> Vec<String> {
    webdav::folder_parts(folder).unwrap()
}

#[tokio::test]
async fn an_upload_makes_the_folders_and_keeps_every_file() {
    let (mock, files) = dav();
    let s = server(&format!("{}{ROOT}", mock.url));
    let folder = parts("Scans/Post & Büro");
    let first = s.upload(&folder, "Brief 100% #1", "pdf", b"eins").await;
    assert_eq!(first.unwrap(), "Scans/Post & Büro/Brief 100% #1.pdf");
    let second = s.upload(&folder, "Brief 100% #1", "pdf", b"zwei").await;
    assert_eq!(second.unwrap(), "Scans/Post & Büro/Brief 100% #1-2.pdf");
    let files = files.lock().unwrap();
    let dir = format!("{ROOT}/Scans/Post%20&%20B%C3%BCro");
    assert_eq!(files[&format!("{dir}/Brief%20100%25%20%231.pdf")], b"eins");
    assert_eq!(
        files[&format!("{dir}/Brief%20100%25%20%231-2.pdf")],
        b"zwei"
    );
    let puts: Vec<Request> = mock
        .requests()
        .into_iter()
        .filter(|r| r.method == "PUT")
        .collect();
    assert_eq!(
        puts.len(),
        2,
        "a taken name is found out without sending the file"
    );
    assert_eq!(puts[0].header("content-type"), Some("application/pdf"));
    assert_eq!(puts[0].header("if-none-match"), Some("*"));
}

#[tokio::test]
async fn a_file_that_appears_in_between_is_not_replaced() {
    // PROPFIND never sees the file, only the PUT finds out
    let mock = Mock::start(|req| match req.method.as_str() {
        "PROPFIND" => status(404),
        "PUT" if req.target.ends_with("/a.pdf") => status(412),
        "PUT" => status(201),
        _ => status(405),
    });
    let name = server(&mock.url).upload(&[], "a", "pdf", b"x").await;
    assert_eq!(name.unwrap(), "a-2.pdf");
}

#[tokio::test]
async fn the_check_tells_ok_or_why() {
    let (mock, _) = dav();
    let url = format!("{}{ROOT}/", mock.url);
    assert_eq!(server(&url).check(&[]).await, Ok(true));
    assert_eq!(server(&url).check(&parts("Neu")).await, Ok(false));
    let wrong = Server::new(&url, USER, "falsch", Duration::from_secs(5)).unwrap();
    assert_eq!(wrong.check(&[]).await, Err(Error::Unauthorized));
    let elsewhere = format!("{}/nichts", mock.url);
    assert_eq!(server(&elsewhere).check(&[]).await, Err(Error::NotFound));
    for (code, want) in [
        (200, Error::NotWebdav),
        (405, Error::NotWebdav),
        (301, Error::Redirect(301)),
        (403, Error::Forbidden),
        (503, Error::Server(503)),
    ] {
        let mock = Mock::start(move |_| status(code));
        assert_eq!(server(&mock.url).check(&[]).await, Err(want), "{code}");
    }
}

#[tokio::test]
async fn a_refused_file_says_why() {
    for (code, want) in [
        (507, Error::Full),
        (413, Error::TooLarge),
        (403, Error::Forbidden),
        (423, Error::Status(423)),
    ] {
        let mock = Mock::start(move |req| match req.method.as_str() {
            "PUT" => status(code),
            _ => status(404),
        });
        let got = server(&mock.url).upload(&[], "a", "pdf", b"x").await;
        assert_eq!(got, Err(want), "{code}");
    }
}

#[tokio::test]
async fn the_password_is_not_sent_after_a_redirect() {
    let other = Mock::start(|_| status(207));
    let to = other.url.clone();
    let to: &'static str = Box::leak(to.into_boxed_str());
    let mock = Mock::start(move |_| Reply::Json(302, vec![("Location", to)], String::new()));
    assert_eq!(
        server(&mock.url).check(&[]).await,
        Err(Error::Redirect(302))
    );
    assert!(other.requests().is_empty());
}

#[test]
fn addresses_and_folders_are_checked() {
    let url = |s: &str| webdav::base_url(s).map(|u| u.to_string());
    assert_eq!(
        url(" cloud.example/remote.php/dav/files/a "),
        Ok("https://cloud.example/remote.php/dav/files/a/".into())
    );
    assert_eq!(url(""), Err(Error::NoUrl));
    assert_eq!(url("ftp://cloud.example"), Err(Error::Scheme));
    assert_eq!(url("https://a:b@cloud.example/"), Err(Error::BadUrl));
    assert!(webdav::is_plain_http("http://nas/dav"));
    assert!(!webdav::is_plain_http("nas/dav"));
    assert_eq!(parts(r" /Scans\Post / "), ["Scans", "Post"]);
    assert!(parts(" / ").is_empty());
    assert_eq!(webdav::folder_parts("a/../b"), Err(Error::BadFolder));
    let t = Duration::from_secs(5);
    let new = |user: &str, pw: &str| Server::new("https://nas/", user, pw, t).unwrap_err();
    assert_eq!(new(" ", "x"), Error::NoUser);
    assert_eq!(new("a", ""), Error::NoPassword);
}

// ---------- saving with a profile ----------

const IDENTITY: &str = r#"{
  "host_id": "1122334455667788",
  "host_mac": "020000000001",
  "host_port": 55265,
  "json_calls": [
    {"sub": "0x0410", "request": {"current_user_id": "user-1"}},
    {"sub": "0x0610", "request": {"prof_id": "prof-1"}}
  ]
}"#;

struct Rig {
    core: Arc<Core>,
    store: Arc<MemoryStore>,
    fake: FakeHandle,
    dir: PathBuf,
}

/// A core with a fake scanner and secrets in memory, saving into `<dir>/out`.
async fn setup(name: &str) -> Rig {
    set_language(Lang::En);
    let dir = std::env::temp_dir().join(format!("lectoscan-webdav-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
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

async fn scan(r: &Rig) -> Vec<(u64, u16)> {
    let page = |shade: u8| {
        let img = image::RgbImage::from_pixel(400, 600, image::Rgb([shade, 90, 128]));
        let mut out = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90)
            .encode_image(&img)
            .unwrap();
        out
    };
    r.fake.pages(1);
    r.fake.images(vec![page(10), page(200)], 400, 600);
    r.core.connect().await;
    let res = r.core.scan(Trigger::Pc).await;
    assert!(res.error.is_none(), "{:?}", res.error);
    res.pages.iter().map(|p| (p.id, 0)).collect()
}

/// The active profile saving to `targets`, with the WebDAV values for `url`.
fn profile(r: &Rig, url: &str, targets: Vec<SaveTarget>) -> Profile {
    let mut p = r.core.settings().active().unwrap().clone();
    p.webdav_url = url.to_owned();
    p.webdav_user = format!(" {USER} ");
    p.webdav_folder = "/Scans/Post/".into();
    p.set_targets(targets);
    p
}

fn store(r: &Rig, p: Profile) -> Result<Profile, String> {
    let secrets = NewSecrets {
        webdav_password: Some(PASSWORD),
        ..NewSecrets::default()
    };
    r.core.save_profile_all(p, &secrets)?;
    Ok(r.core.settings().active().unwrap().clone())
}

async fn save(r: &Rig, order: &[(u64, u16)], name: &str) -> Result<Saved, String> {
    let p = r.core.settings().active().unwrap().clone();
    r.core.save_as(order, Some(name), &p).await
}

fn names_in(dir: &std::path::Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .map(|d| {
            d.map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

#[tokio::test]
async fn a_profile_saves_to_webdav_only() {
    let (mock, files) = dav();
    let r = setup("only").await;
    let url = format!("{}{ROOT}", mock.url);
    let p = store(&r, profile(&r, &url, vec![SaveTarget::Webdav])).unwrap();
    // stored and read again it is still WebDAV only, tidied up
    assert_eq!(p.targets, [SaveTarget::Webdav]);
    assert_eq!(
        (p.webdav_user.as_str(), p.webdav_folder.as_str()),
        (USER, "Scans/Post")
    );
    let order = scan(&r).await;
    let saved = save(&r, &order, "Brief").await.unwrap();
    assert_eq!(saved.webdav, ["Scans/Post/Brief.pdf"]);
    assert_eq!((&saved.path, &saved.webdav_error), (&None, &None));
    assert!(saved.note().unwrap().contains("Scans/Post/Brief.pdf"));
    assert!(names_in(&r.dir.join("out")).is_empty(), "no copy here");
    assert!(files.lock().unwrap()[&format!("{ROOT}/Scans/Post/Brief.pdf")].starts_with(b"%PDF"));
    // it is in the list of saved documents
    let history = std::fs::read_to_string(r.dir.join("history.json")).unwrap();
    assert!(history.contains("Scans/Post/Brief.pdf"));
    // the password, the user, the server and the folder never appear
    let log = r.core.diagnostics(&Environment {
        os: "Testsystem".into(),
        webview: None,
    });
    let host = mock.url.trim_start_matches("http://");
    for s in [PASSWORD, host, "Scans/Post"] {
        assert!(!log.contains(s), "the diagnostics hold {s:?}:\n{log}");
    }
    let settings = std::fs::read_to_string(r.dir.join("settings.json")).unwrap();
    assert!(!settings.contains(PASSWORD));
}

/// Without a folder there are no files to count past: the names given are remembered (#18).
#[tokio::test]
async fn the_number_counts_on_without_a_folder() {
    let (mock, files) = dav();
    let r = setup("number").await;
    let url = format!("{}{ROOT}", mock.url);
    let mut p = profile(&r, &url, vec![SaveTarget::Webdav]);
    p.name_pattern = "Scan {nr}".into();
    let p = store(&r, p).unwrap();
    for n in 1..=3 {
        let order = scan(&r).await;
        assert_eq!(r.core.suggested_name(&[order[0].0]), format!("Scan {n}"));
        let saved = r.core.save_as(&order, None, &p).await.unwrap();
        assert_eq!(saved.webdav, [format!("Scans/Post/Scan {n}.pdf")]);
        // taking it off the list does not give its number away again
        for e in r.core.recent_entries() {
            r.core.recent_remove(e.id).unwrap();
        }
    }
    let pdfs = |f: &Files| {
        f.lock()
            .unwrap()
            .keys()
            .filter(|k| k.ends_with(".pdf"))
            .count()
    };
    assert_eq!(pdfs(&files), 3);
    // what is taken off the list leaves no name on the disk
    let kept = std::fs::read_to_string(r.dir.join("history.json")).unwrap();
    assert!(!kept.contains("Scan 1"), "{kept}");
    // after a restart too, and another profile counts for itself
    let again = Core::new(AppDirs {
        base: r.dir.clone(),
    });
    assert_eq!(again.suggested_name(&[]), "Scan 4");
    let other = Profile {
        id: "another".into(),
        ..p
    };
    assert_eq!(again.suggested_name_for(&other, &[]), "Scan 1");
}

#[tokio::test]
async fn folder_and_webdav_both_get_the_pdf() {
    let (mock, files) = dav();
    let r = setup("both").await;
    let out = SaveTarget::folder(r.dir.join("out"));
    let url = format!("{}{ROOT}", mock.url);
    let p = store(&r, profile(&r, &url, vec![out.clone(), SaveTarget::Webdav])).unwrap();
    assert_eq!(p.targets, [out, SaveTarget::Webdav]);
    let order = scan(&r).await;
    let saved = save(&r, &order, "Brief").await.unwrap();
    let here = std::fs::read(saved.path.unwrap()).unwrap();
    assert_eq!(
        files.lock().unwrap()[&format!("{ROOT}/Scans/Post/Brief.pdf")],
        here
    );
}

#[tokio::test]
async fn jpegs_go_to_webdav_too() {
    let (mock, files) = dav();
    let r = setup("jpeg").await;
    let mut p = profile(&r, &format!("{}{ROOT}", mock.url), vec![SaveTarget::Webdav]);
    p.format = Format::Jpeg;
    store(&r, p).unwrap();
    let order = scan(&r).await;
    let saved = save(&r, &order, "Foto").await.unwrap();
    assert_eq!(saved.webdav.len(), 2);
    assert!(saved.path.is_none());
    let files = files.lock().unwrap();
    for n in &saved.webdav {
        assert!(
            files[&format!("{ROOT}/{n}")].starts_with(&[0xFF, 0xD8]),
            "{n}"
        );
    }
}

#[tokio::test]
async fn a_failed_upload_keeps_the_scan_in_the_folder() {
    for format in [Format::Pdf, Format::Jpeg] {
        let mock = Mock::start(|_| status(503));
        let r = setup(&format!("fail-{format:?}")).await;
        let mut p = profile(&r, &mock.url, vec![SaveTarget::Webdav]);
        p.format = format;
        store(&r, p).unwrap();
        let order = scan(&r).await;
        let saved = save(&r, &order, "Brief").await.unwrap();
        assert!(saved.path.is_some() && saved.webdav.is_empty());
        assert!(saved.webdav_error.as_ref().unwrap().contains("503"));
        assert!(saved.note().unwrap().contains("The file is in the folder."));
        let want = if format == Format::Pdf { 1 } else { 2 };
        assert_eq!(names_in(&r.dir.join("out")).len(), want, "{format:?}");
    }
}

#[tokio::test]
async fn without_server_and_folder_the_pages_stay() {
    for format in [Format::Pdf, Format::Jpeg] {
        let mock = Mock::start(|_| status(503));
        let r = setup(&format!("none-{format:?}")).await;
        // a file where the folder should be
        std::fs::write(r.dir.join("out"), b"x").unwrap();
        let mut p = profile(&r, &mock.url, vec![SaveTarget::Webdav]);
        p.format = format;
        store(&r, p).unwrap();
        let order = scan(&r).await;
        let e = save(&r, &order, "Brief").await.unwrap_err();
        assert!(
            e.contains("503") && e.contains("The pages stay here."),
            "{e}"
        );
        // still there: another try reaches the server again
        let before = mock.requests().len();
        assert!(save(&r, &order, "Brief").await.is_err());
        assert!(mock.requests().len() > before);
    }
}

#[tokio::test]
async fn the_password_goes_with_the_target() {
    let r = setup("password").await;
    let url = "https://cloud.example/dav";
    let p = profile(&r, url, vec![SaveTarget::Webdav]);
    let plain = |p: Profile| r.core.save_profile_all(p, &NewSecrets::default());
    assert!(plain(p.clone()).is_err(), "no password yet");
    let mut nobody = p.clone();
    nobody.webdav_user = " ".into();
    assert!(store(&r, nobody).is_err());
    let mut outside = p.clone();
    outside.webdav_folder = "../other".into();
    assert!(store(&r, outside).is_err());
    let p = store(&r, p).unwrap();
    assert_eq!(r.store.ids_of(Kind::WebdavPassword), [p.id.as_str()]);
    plain(p.clone()).unwrap();
    assert_eq!(r.store.ids_of(Kind::WebdavPassword).len(), 1, "kept");
    let mut p = p;
    p.set_targets(vec![SaveTarget::folder(r.dir.join("out"))]);
    plain(p).unwrap();
    assert!(r.store.ids_of(Kind::WebdavPassword).is_empty());
}

#[tokio::test]
async fn webdav_is_offered_when_the_profile_asks() {
    let r = setup("ask").await;
    let out = SaveTarget::folder(r.dir.join("out"));
    let p = profile(&r, "https://cloud.example/dav", vec![out.clone()]);
    let offer = |p: &Profile| -> Vec<(SaveTarget, bool)> {
        let list = r.core.target_choices(p);
        list.into_iter().map(|c| (c.target, c.on)).collect()
    };
    let both = [(out.clone(), true), (SaveTarget::Webdav, false)];
    assert_eq!(offer(&p), both);
    let mut without = p.clone();
    without.webdav_url.clear();
    assert_eq!(offer(&without), [(out, true)]);
}

#[test]
fn every_message_is_filled_in() {
    use webdav::Error as E;
    let why = || "der Grund".to_owned();
    for e in [E::Certificate(why()), E::Connect(why()), E::Other(why())] {
        let m = webdav::error_message(&e);
        assert!(m.contains("der Grund") && !m.contains('{'), "{m}");
    }
    for e in [E::Redirect(599), E::Server(599), E::Status(599)] {
        let m = webdav::error_message(&e);
        assert!(m.contains("599") && !m.contains('{'), "{m}");
    }
}

/// Against a real server, by hand (say a throwaway Nextcloud): needs `LECTOSCAN_WEBDAV_URL`,
/// `LECTOSCAN_WEBDAV_USER` and `LECTOSCAN_WEBDAV_PASSWORD`. Makes a new folder there.
#[tokio::test]
#[ignore]
async fn a_real_server_takes_the_scans() {
    let var = |n: &str| std::env::var(n).unwrap_or_else(|_| panic!("{n} is not set"));
    let url = var("LECTOSCAN_WEBDAV_URL");
    let (user, password) = (
        var("LECTOSCAN_WEBDAV_USER"),
        var("LECTOSCAN_WEBDAV_PASSWORD"),
    );
    let r = setup("real").await;
    let folder = format!("Lectoscan-Test {}/Post & Büro #1", std::process::id());
    let check = |pw: &'static str, given: Option<String>| {
        let (core, url, user, folder) = (&r.core, &url, &user, &folder);
        async move {
            let pw = given.unwrap_or_else(|| pw.to_owned());
            core.check_webdav(url, user, folder, Some(&pw), "").await
        }
    };
    eprintln!("wrong password: {:?}", check("falsch", None).await);
    let before = check("", Some(password.clone())).await.unwrap();
    assert!(before.contains("creates the folder"), "{before}");
    let mut p = profile(&r, &url, vec![SaveTarget::Webdav]);
    p.webdav_user = user.clone();
    p.webdav_folder = folder.clone();
    let secrets = NewSecrets {
        webdav_password: Some(&password),
        ..NewSecrets::default()
    };
    r.core.save_profile_all(p, &secrets).unwrap();
    let order = scan(&r).await;
    for want in ["Brief 100% Ü.pdf", "Brief 100% Ü-2.pdf"] {
        let saved = save(&r, &order, "Brief 100% Ü").await.unwrap();
        assert_eq!(saved.webdav_error, None);
        assert_eq!(saved.webdav, [format!("{folder}/{want}")]);
    }
    let after = check("", Some(password.clone())).await.unwrap();
    assert!(!after.contains("creates the folder"), "{after}");
    // what lies there is the PDF
    let mut at = webdav::base_url(&url).unwrap();
    at.path_segments_mut()
        .unwrap()
        .pop_if_empty()
        .extend(folder.split('/'))
        .push("Brief 100% Ü-2.pdf");
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let get = http.get(at).basic_auth(&user, Some(&password)).send();
    let body = get.await.unwrap().bytes().await.unwrap();
    assert!(body.starts_with(b"%PDF") && body.len() > 1000);
    eprintln!("{} bytes read back", body.len());
}
