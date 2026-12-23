//! A WebDAV server as a destination, against a small server in the test that keeps files and
//! folders in memory: uploads with folders made on the way, no file ever replaced, clear errors,
//! and the scan kept in the folder when uploading fails.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use lectoscan_app::webdav::{self, Error, Server};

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
