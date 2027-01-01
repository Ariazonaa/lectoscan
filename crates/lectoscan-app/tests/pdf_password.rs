//! PDF/A by default, or a PDF with a password per profile; the password lives in the credential
//! store (here an in-memory one), never in the settings file.

use std::path::PathBuf;
use std::sync::Arc;

use lectoscan_app::core::{AppDirs, Core};
use lectoscan_app::i18n::{Lang, set_language};
use lectoscan_app::profiles::{Format, PdfProtection, Profile};
use lectoscan_app::secrets::{Kind, MemoryStore, SecretStore};
use lectoscan_net::Trigger;
use lectoscan_net::fake::{FakeHandle, FakeScanner};

const IDENTITY: &str = r#"{
  "host_id": "1122334455667788",
  "host_mac": "020000000001",
  "host_port": 55265,
  "json_calls": [
    {"sub": "0x0410", "request": {"current_user_id": "user-1"}},
    {"sub": "0x0610", "request": {"prof_id": "prof-1"}}
  ]
}"#;

const SECRET: &str = "Kennwort-4711";

fn temp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("lectoscan-pdfpw-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A core with a fake scanner and an in-memory password store, saving into `<dir>/out`, without
/// cropping, turning and text recognition (fast).
async fn setup(name: &str) -> (Arc<Core>, Arc<MemoryStore>, FakeHandle, PathBuf) {
    setup_with(name, Arc::new(MemoryStore::default())).await
}

async fn setup_with(
    name: &str,
    store: Arc<MemoryStore>,
) -> (Arc<Core>, Arc<MemoryStore>, FakeHandle, PathBuf) {
    set_language(Lang::De);
    let dir = temp(name);
    std::fs::write(dir.join("identity.json"), IDENTITY).unwrap();
    let (ep, h) = FakeScanner::start().await;
    let core = Arc::new(
        Core::with_endpoint(AppDirs { base: dir.clone() }, ep)
            .with_secret_store(store.clone() as Arc<dyn SecretStore>),
    );
    let mut s = core.settings();
    s.folder = dir.join("out");
    s.crop = false;
    s.auto_rotate = false;
    s.ocr = false;
    core.set_settings(s).unwrap();
    (core, store, h, dir)
}

fn page(shade: u8) -> Vec<u8> {
    let img = image::RgbImage::from_pixel(400, 600, image::Rgb([shade, 255 - shade, 128]));
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90)
        .encode_image(&img)
        .unwrap();
    out
}

/// Scans two pages; returns their ids.
async fn scan(core: &Core, h: &FakeHandle) -> Vec<u64> {
    h.pages(1);
    h.images(vec![page(10), page(200)], 400, 600);
    core.connect().await;
    let r = core.scan(Trigger::Pc).await;
    assert!(r.error.is_none(), "{:?}", r.error);
    r.pages.iter().map(|p| p.id).collect()
}

fn locked(p: &Profile) -> Profile {
    Profile {
        pdf_protection: PdfProtection::Password,
        ..p.clone()
    }
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

#[tokio::test]
async fn pdfs_are_pdf_a_unless_the_profile_has_a_password() {
    let (core, store, h, dir) = setup("both").await;
    let ids = scan(&core, &h).await;
    let order: Vec<(u64, u16)> = ids.iter().map(|id| (*id, 0)).collect();

    // the default: PDF/A-2u
    let path = core
        .save_pdf(&order, Some("Archiv"))
        .await
        .unwrap()
        .path
        .unwrap();
    let pdf = std::fs::read(&path).unwrap();
    assert!(contains(&pdf, b"<pdfaid:part>2</pdfaid:part>"));
    assert!(contains(
        &pdf,
        b"<pdfaid:conformance>U</pdfaid:conformance>"
    ));
    assert!(contains(&pdf, b"/S /GTS_PDFA1"));
    assert!(!contains(&pdf, b"/Encrypt"));
    assert!(contains(
        &pdf,
        b"<rdf:li xml:lang=\"x-default\">Archiv</rdf:li>"
    ));

    // with a password: encrypted, nothing of PDF/A, the JPEGs not in clear
    let active = core.settings().active().unwrap().clone();
    core.save_profile_with(locked(&active), Some(SECRET))
        .unwrap();
    assert_eq!(
        store.get(Kind::PdfPassword, &active.id),
        Ok(Some(SECRET.to_owned()))
    );
    let path = core
        .save_pdf(&order, Some("Geheim"))
        .await
        .unwrap()
        .path
        .unwrap();
    let pdf = std::fs::read(&path).unwrap();
    assert!(contains(&pdf, b"/Encrypt"));
    assert!(contains(&pdf, b"/V 5 /R 6"));
    assert!(!contains(&pdf, b"pdfaid"));
    assert!(!contains(&pdf, b"GTS_PDFA1"));
    let jpeg = core.page_jpeg(ids[0]).unwrap();
    assert!(!contains(&pdf, &jpeg));

    // nor in the backup or the diagnostics, which leave the PC
    let outside = temp("both-export");
    core.export_backup(&outside.join("sicherung.json")).unwrap();
    let backup = std::fs::read_to_string(outside.join("sicherung.json")).unwrap();
    assert!(
        backup.contains("\"pdf_protection\": \"password\""),
        "{backup}"
    );
    assert!(!backup.contains(SECRET), "{backup}");
    let env = lectoscan_app::diag::Environment {
        os: "Testsystem".into(),
        webview: None,
    };
    let diag = core.diagnostics(&env);
    assert!(diag.contains("PDF with password"), "{diag}");
    assert!(!diag.contains(SECRET), "{diag}");
    let _ = std::fs::remove_dir_all(&outside);

    // the password is in no file of the app folder
    for entry in walk(&dir) {
        let bytes = std::fs::read(&entry).unwrap();
        assert!(!contains(&bytes, SECRET.as_bytes()), "{}", entry.display());
    }
    let settings = std::fs::read_to_string(dir.join("settings.json")).unwrap();
    assert!(
        settings.contains("\"pdf_protection\": \"password\""),
        "{settings}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

fn walk(dir: &std::path::Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            out.extend(walk(&p));
        } else {
            out.push(p);
        }
    }
    out
}

#[tokio::test]
async fn button_scans_use_the_stored_password_of_their_profile() {
    let (core, _store, h, dir) = setup("button").await;
    let mut other = core.settings().profiles[1].clone();
    // setup redirects only the active profile. Keep this one inside the test folder too.
    other.folder = dir.join("other");
    core.save_profile_with(locked(&other), Some(SECRET))
        .unwrap();
    let ids = scan(&core, &h).await;
    let (profile, gone) = core.bound_profile(&other.id);
    assert!(!gone);
    let order: Vec<(u64, u16)> = ids.iter().map(|id| (*id, 0)).collect();
    let path = core
        .save_as(&order, None, &profile)
        .await
        .unwrap()
        .path
        .unwrap();
    assert!(path.starts_with(&dir));
    assert!(contains(&std::fs::read(path).unwrap(), b"/Encrypt"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn without_its_password_nothing_is_written_and_the_pages_stay() {
    let (core, store, h, dir) = setup("missing").await;
    let active = core.settings().active().unwrap().clone();
    core.save_profile_with(locked(&active), Some(SECRET))
        .unwrap();
    let ids = scan(&core, &h).await;
    // the credential store lost it (another PC after a backup, a cleaned keychain)
    store.delete(Kind::PdfPassword, &active.id).unwrap();
    let order: Vec<(u64, u16)> = ids.iter().map(|id| (*id, 0)).collect();
    let err = core.save_pdf(&order, Some("Brief")).await.unwrap_err();
    assert!(err.contains("kein Passwort hinterlegt"), "{err}");
    assert!(err.contains(&active.name), "{err}");
    assert!(!dir.join("out").join("Brief.pdf").exists());
    assert_eq!(core.held_pages(), 2, "the pages stay for another try");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn an_unreachable_store_is_said_plainly() {
    let store = Arc::new(MemoryStore::broken("no secret service"));
    let (core, _store, h, dir) = setup_with("broken", store).await;
    let active = core.settings().active().unwrap().clone();
    let err = core
        .save_profile_with(locked(&active), Some(SECRET))
        .unwrap_err();
    assert!(err.contains("Passwortspeicher"), "{err}");
    assert!(err.contains("no secret service"), "{err}");
    // the profile stays as it was
    assert_eq!(
        core.settings().active().unwrap().pdf_protection,
        PdfProtection::Archive
    );
    // PDF/A profiles never ask the store
    let ids = scan(&core, &h).await;
    let order: Vec<(u64, u16)> = ids.iter().map(|id| (*id, 0)).collect();
    core.save_pdf(&order, Some("Archiv"))
        .await
        .unwrap()
        .path
        .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_password_profile_needs_a_password_once() {
    let (core, store, _h, dir) = setup("needs").await;
    let active = core.settings().active().unwrap().clone();
    let err = core.save_profile_with(locked(&active), None).unwrap_err();
    assert_eq!(err, "Bitte ein Passwort eingeben");
    let err = core
        .save_profile_with(locked(&active), Some(""))
        .unwrap_err();
    assert_eq!(err, "Bitte ein Passwort eingeben");
    assert!(store.ids().is_empty());
    // given once, later edits keep it without asking again
    core.save_profile_with(locked(&active), Some(SECRET))
        .unwrap();
    let renamed = Profile {
        name: "Bank".into(),
        ..locked(&active)
    };
    core.save_profile_with(renamed.clone(), None).unwrap();
    assert!(core.has_pdf_password(&active.id).unwrap());
    // a new password replaces the old one
    core.save_profile_with(renamed, Some("neu")).unwrap();
    assert_eq!(
        store.get(Kind::PdfPassword, &active.id),
        Ok(Some("neu".to_owned()))
    );
    // JPEG profiles need none (the choice only counts for PDF)
    let jpeg = Profile {
        id: String::new(),
        name: "Fotos".into(),
        format: Format::Jpeg,
        ..locked(&active)
    };
    core.save_profile_with(jpeg, None).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn new_profiles_keep_their_password_under_their_new_id() {
    let (core, store, _h, dir) = setup("new").await;
    let base = core.settings().active().unwrap().clone();
    let new = Profile {
        id: String::new(),
        name: "Steuer".into(),
        ..locked(&base)
    };
    let s = core.save_profile_with(new, Some(SECRET)).unwrap();
    let added = s.profiles.last().unwrap();
    assert_eq!(added.name, "Steuer");
    assert!(!added.id.is_empty());
    assert_eq!(store.ids(), std::slice::from_ref(&added.id));
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn back_to_pdf_a_or_deleted_the_password_goes() {
    let (core, store, _h, dir) = setup("forget").await;
    let s = core.settings();
    let (a, b) = (s.profiles[0].clone(), s.profiles[1].clone());
    core.save_profile_with(locked(&a), Some("a")).unwrap();
    core.save_profile_with(locked(&b), Some("b")).unwrap();
    assert_eq!(store.ids().len(), 2);
    // a back to PDF/A
    core.save_profile(a.clone()).unwrap();
    assert_eq!(store.ids(), std::slice::from_ref(&b.id));
    // b deleted
    core.delete_profile(&b.id).unwrap();
    assert!(store.ids().is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}
