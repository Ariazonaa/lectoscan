//! S3 storage as a destination, against a small server in the test that keeps files in memory:
//! no file ever replaced, clear errors, and the scan kept in the folder when uploading fails.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use lectoscan_app::core::{AppDirs, Core, NewSecrets, Saved};
use lectoscan_app::i18n::{Lang, set_language};
use lectoscan_app::profiles::{Format, Profile, SaveTarget};
use lectoscan_app::s3::{self, Bucket, Error, Place};
use lectoscan_app::secrets::{Kind, MemoryStore, SecretStore};
use lectoscan_app::webdav::Error as Web;
use lectoscan_net::Trigger;
use lectoscan_net::fake::{FakeHandle, FakeScanner};

mod common;
use common::{Mock, Reply, Request};

const KEY: &str = "GK-made-up";
/// Made up for the tests.
const SECRET: &str = "made-up-secret-9Qx";

type Files = Arc<Mutex<BTreeMap<String, Vec<u8>>>>;

fn status(code: u16) -> Reply {
    Reply::Json(code, Vec::new(), String::new())
}

fn refusal(code: u16, name: &str) -> Reply {
    let text = format!("<?xml version=\"1.0\"?><Error><Code>{name}</Code></Error>");
    Reply::Json(code, Vec::new(), text)
}

/// S3 with the bucket `scans`.
fn storage() -> (Mock, Files) {
    let files: Files = Arc::default();
    let kept = files.clone();
    (Mock::start(move |req| answer(req, &kept)), files)
}

fn answer(req: &Request, files: &Files) -> Reply {
    let auth = req.header("authorization").unwrap_or_default();
    if !auth.starts_with(&format!("AWS4-HMAC-SHA256 Credential={KEY}/")) {
        return refusal(403, "InvalidAccessKeyId");
    }
    let mut files = files.lock().unwrap();
    let path = req.target.clone();
    match req.method.as_str() {
        "GET" if path.starts_with("/scans?") => Reply::Json(
            200,
            Vec::new(),
            "<ListBucketResult></ListBucketResult>".into(),
        ),
        "GET" => refusal(404, "NoSuchBucket"),
        "HEAD" if files.contains_key(&path) => status(200),
        "HEAD" => status(404),
        "PUT" if req.header("if-none-match") == Some("*") && files.contains_key(&path) => {
            refusal(412, "PreconditionFailed")
        }
        "PUT" => {
            files.insert(path, req.body.clone());
            status(200)
        }
        _ => status(405),
    }
}

fn place(url: &str) -> Place {
    Place {
        url: url.to_owned(),
        region: String::new(),
        bucket: " scans ".into(),
        folder: "/Scans/Post & Büro/".into(),
        key_id: KEY.into(),
    }
}

fn bucket(url: &str) -> Bucket {
    Bucket::new(&place(url), SECRET, Duration::from_secs(5)).unwrap()
}

#[tokio::test]
async fn an_upload_keeps_every_file() {
    let (mock, files) = storage();
    let b = bucket(&mock.url);
    let first = b.upload("Brief 100% #1+ä", "pdf", b"eins").await;
    assert_eq!(first.unwrap(), "Scans/Post & Büro/Brief 100% #1+ä.pdf");
    let second = b.upload("Brief 100% #1+ä", "pdf", b"zwei").await;
    assert_eq!(second.unwrap(), "Scans/Post & Büro/Brief 100% #1+ä-2.pdf");
    let dir = "/scans/Scans/Post%20%26%20B%C3%BCro";
    let files = files.lock().unwrap();
    let name = "Brief%20100%25%20%231%2B%C3%A4";
    assert_eq!(files[&format!("{dir}/{name}.pdf")], b"eins");
    assert_eq!(files[&format!("{dir}/{name}-2.pdf")], b"zwei");
    let puts: Vec<Request> = mock
        .requests()
        .into_iter()
        .filter(|r| r.method == "PUT")
        .collect();
    assert_eq!(puts.len(), 2, "a taken name is found without sending");
    assert_eq!(puts[0].header("if-none-match"), Some("*"));
    assert_eq!(puts[0].header("content-type"), Some("application/pdf"));
}

#[tokio::test]
async fn a_file_that_appears_in_between_is_not_replaced() {
    let mock = Mock::start(|req| match req.method.as_str() {
        "HEAD" => status(404),
        "PUT" if req.target.ends_with("/a.pdf") => refusal(412, "PreconditionFailed"),
        _ => status(200),
    });
    let name = bucket(&mock.url).upload("a", "pdf", b"x").await;
    assert_eq!(name.unwrap(), "Scans/Post & Büro/a-2.pdf");
}

#[tokio::test]
async fn a_service_without_the_condition_still_takes_a_free_name() {
    let mock = Mock::start(|req| match req.method.as_str() {
        "HEAD" => status(404),
        _ if req.header("if-none-match").is_some() => refusal(501, "NotImplemented"),
        _ => status(200),
    });
    assert!(bucket(&mock.url).upload("a", "pdf", b"x").await.is_ok());
}

#[tokio::test]
async fn a_key_that_may_not_look_is_refused_before_anything_is_written() {
    let mock = Mock::start(|_| status(403));
    let got = bucket(&mock.url).upload("a", "pdf", b"x").await;
    assert_eq!(got, Err(Error::Forbidden));
    assert!(mock.requests().iter().all(|r| r.method == "HEAD"));
}

#[tokio::test]
async fn the_check_tells_ok_or_why() {
    let (mock, _) = storage();
    assert_eq!(bucket(&mock.url).check().await, Ok(()));
    let other = |change: &dyn Fn(&mut Place)| {
        let mut p = place(&mock.url);
        change(&mut p);
        Bucket::new(&p, SECRET, Duration::from_secs(5)).unwrap()
    };
    let wrong = other(&|p| p.key_id = "nobody".into());
    assert_eq!(wrong.check().await, Err(Error::KeyRefused));
    let elsewhere = other(&|p| p.bucket = "other".into());
    assert_eq!(elsewhere.check().await, Err(Error::BucketMissing));
    for (code, name, want) in [
        (403, "SignatureDoesNotMatch", Error::KeyRefused),
        (403, "RequestTimeTooSkewed", Error::Clock),
        (403, "AccessDenied", Error::Forbidden),
        (400, "AuthorizationHeaderMalformed", Error::Region),
        (301, "PermanentRedirect", Error::Region),
        (503, "SlowDown", Error::Server(Web::Server(503))),
        (404, "", Error::NotS3),
        (200, "a web page", Error::NotS3),
    ] {
        let mock = Mock::start(move |_| match name {
            "" => status(code),
            _ => refusal(code, name),
        });
        assert_eq!(bucket(&mock.url).check().await, Err(want), "{code} {name}");
    }
}

#[test]
fn what_is_typed_is_checked() {
    let with = |change: &dyn Fn(&mut Place)| {
        let mut p = place("s3.example");
        change(&mut p);
        p.checked()
    };
    let ok = with(&|_| {}).unwrap();
    assert_eq!(
        (ok.bucket.as_str(), ok.folder.as_str()),
        ("scans", "Scans/Post & Büro")
    );
    assert_eq!(with(&|p| p.url.clear()), Err(Error::Server(Web::NoUrl)));
    assert_eq!(with(&|p| p.bucket.clear()), Err(Error::NoBucket));
    for bad in ["ab", "a/b/c", "s3://scans", "...", "büro"] {
        assert_eq!(with(&|p| p.bucket = bad.into()), Err(Error::BadBucket));
    }
    assert_eq!(with(&|p| p.key_id = " ".into()), Err(Error::NoKey));
    assert_eq!(
        with(&|p| p.folder = "a/../b".into()),
        Err(Error::Server(Web::BadFolder))
    );
    let none = Bucket::new(&place("s3.example"), " ", Duration::from_secs(5));
    assert_eq!(none.unwrap_err(), Error::NoSecret);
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
    let dir = std::env::temp_dir().join(format!("lectoscan-s3-{}-{name}", std::process::id()));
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

fn store(r: &Rig, s3: Place, format: Format, targets: Vec<SaveTarget>) -> Result<Profile, String> {
    let mut p = r.core.settings().active().unwrap().clone();
    p.s3 = s3;
    p.format = format;
    p.set_targets(targets);
    let secrets = NewSecrets {
        s3_secret: Some(SECRET),
        ..NewSecrets::default()
    };
    r.core.save_profile_all(p, &secrets)?;
    Ok(r.core.settings().active().unwrap().clone())
}

async fn save(r: &Rig, order: &[(u64, u16)]) -> Result<Saved, String> {
    let p = r.core.settings().active().unwrap().clone();
    r.core.save_as(order, Some("Brief"), &p).await
}

#[tokio::test]
async fn a_profile_saves_to_s3_only() {
    for (format, pages) in [(Format::Pdf, 1), (Format::Jpeg, 2)] {
        let (mock, files) = storage();
        let r = setup(&format!("only-{format:?}")).await;
        store(&r, place(&mock.url), format, vec![SaveTarget::S3]).unwrap();
        let order = scan(&r).await;
        let saved = save(&r, &order).await.unwrap();
        assert_eq!(saved.s3.len(), pages);
        assert!(saved.path.is_none() && saved.s3_error.is_none());
        assert!(saved.note().unwrap().contains(&saved.s3[0]));
        assert_eq!(files.lock().unwrap().len(), pages);
        assert!(!r.dir.join("out").exists());
        let recent = r.core.recent();
        assert_eq!(recent[0].entry.s3.as_ref(), saved.s3.first());
        let settings = std::fs::read_to_string(r.dir.join("settings.json")).unwrap();
        assert!(!settings.contains(SECRET));
    }
}

#[tokio::test]
async fn a_failed_upload_keeps_the_scan_in_the_folder() {
    for (format, want) in [(Format::Pdf, 1), (Format::Jpeg, 2)] {
        let mock = Mock::start(|_| status(503));
        let r = setup(&format!("fail-{format:?}")).await;
        store(&r, place(&mock.url), format, vec![SaveTarget::S3]).unwrap();
        let order = scan(&r).await;
        let saved = save(&r, &order).await.unwrap();
        assert!(saved.path.is_some() && saved.s3.is_empty());
        assert!(saved.note().unwrap().contains("The file is in the folder."));
        let kept = std::fs::read_dir(r.dir.join("out")).unwrap().count();
        assert_eq!(kept, want, "{format:?}");
    }
}

#[tokio::test]
async fn without_service_and_folder_the_pages_stay() {
    for format in [Format::Pdf, Format::Jpeg] {
        let mock = Mock::start(|_| status(503));
        let r = setup(&format!("none-{format:?}")).await;
        // a file where the folder should be
        std::fs::write(r.dir.join("out"), b"x").unwrap();
        store(&r, place(&mock.url), format, vec![SaveTarget::S3]).unwrap();
        let order = scan(&r).await;
        let e = save(&r, &order).await.unwrap_err();
        assert!(
            e.contains("503") && e.contains("The pages stay here."),
            "{e}"
        );
    }
}

#[tokio::test]
async fn the_secret_key_goes_with_the_target() {
    let r = setup("secret").await;
    let p = place("https://s3.example");
    let p = store(&r, p, Format::Pdf, vec![SaveTarget::S3]).unwrap();
    assert_eq!(r.store.ids_of(Kind::S3Secret), [p.id.as_str()]);
    let plain = |p: Profile| r.core.save_profile_all(p, &NewSecrets::default());
    plain(p.clone()).unwrap();
    assert_eq!(r.store.ids_of(Kind::S3Secret).len(), 1, "kept");
    let mut p = p;
    p.set_targets(vec![SaveTarget::folder(r.dir.join("out"))]);
    plain(p.clone()).unwrap();
    assert!(r.store.ids_of(Kind::S3Secret).is_empty());
    p.set_targets(vec![SaveTarget::S3]);
    assert!(plain(p).is_err(), "no secret key any more");
}

/// Against a real service, by hand (say a throwaway MinIO): needs `LECTOSCAN_S3_URL`,
/// `LECTOSCAN_S3_BUCKET`, `LECTOSCAN_S3_KEY` and `LECTOSCAN_S3_SECRET`, and
/// `LECTOSCAN_S3_REGION` where the service has one. Makes a new folder there.
#[tokio::test]
#[ignore]
async fn a_real_service_takes_the_scans() {
    set_language(Lang::En);
    let var = |n: &str| std::env::var(n).unwrap_or_else(|_| panic!("{n} is not set"));
    let secret = var("LECTOSCAN_S3_SECRET");
    let p = Place {
        url: var("LECTOSCAN_S3_URL"),
        region: std::env::var("LECTOSCAN_S3_REGION").unwrap_or_default(),
        bucket: var("LECTOSCAN_S3_BUCKET"),
        folder: format!("Lectoscan-Test {}/Post & Büro #1+(ä)", std::process::id()),
        key_id: var("LECTOSCAN_S3_KEY"),
    };
    let open = |p: &Place, s: &str| Bucket::new(p, s, Duration::from_secs(20)).unwrap();
    let b = open(&p, &secret);
    b.check().await.unwrap();
    for want in ["Brief 100% Ü.pdf", "Brief 100% Ü-2.pdf"] {
        let at = b.upload("Brief 100% Ü", "pdf", b"%PDF made up").await;
        assert_eq!(at.unwrap(), format!("{}/{want}", p.folder));
    }
    let show = |what: &str, e: Error| eprintln!("{what}: {e:?} {}", s3::error_message(&e));
    show("wrong secret", open(&p, "wrong").check().await.unwrap_err());
    let missing = Place {
        bucket: "not-there-at-all".into(),
        ..p.clone()
    };
    show(
        "no bucket",
        open(&missing, &secret).check().await.unwrap_err(),
    );
    show(
        "no bucket, upload",
        open(&missing, &secret)
            .upload("a", "pdf", b"x")
            .await
            .unwrap_err(),
    );
    let region = Place {
        region: "xx-wrong-1".into(),
        ..p
    };
    match open(&region, &secret).check().await {
        Ok(()) => eprintln!("wrong region: the service takes any"),
        Err(e) => show("wrong region", e),
    }
}
