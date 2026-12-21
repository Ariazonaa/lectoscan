//! Checking a scan before saving, end to end: the made-up test pages come through the test
//! scanner, are read like real scans, and the review shows what was read, reads it again after a
//! turn or in another language, and marks the pages worth a look. Windows and macOS only, like
//! the other tests that need text recognition here (their own text recognition is always there).
#![cfg(any(windows, target_os = "macos"))]

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use lectoscan_app::core::{AppDirs, Core, ScanResult};
use lectoscan_net::Trigger;
use lectoscan_net::fake::{FakeHandle, FakeScanner};

/// The text drawing of the test page generator (bundled Go fonts), shared rather than copied.
#[allow(dead_code)]
#[path = "../../../tools/lectoscan-cli/examples/test-pages/draw.rs"]
mod draw;
/// The made-up scans of `test-pages scans`.
#[allow(dead_code)]
#[path = "../../../tools/lectoscan-cli/examples/test-pages/scans.rs"]
mod scans;

const IDENTITY: &str = r#"{
  "host_id": "1122334455667788",
  "host_mac": "020000000001",
  "host_port": 55265,
  "json_calls": [
    {"sub": "0x0410", "request": {"current_user_id": "user-1"}},
    {"sub": "0x0610", "request": {"prof_id": "prof-1"}}
  ]
}"#;

async fn setup(name: &str) -> (Arc<Core>, FakeHandle, PathBuf) {
    let dir = std::env::temp_dir().join(format!(
        "lectoscan-review-e2e-{}-{name}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("identity.json"), IDENTITY).unwrap();
    let (ep, h) = FakeScanner::start().await;
    let core = Arc::new(Core::with_endpoint(AppDirs { base: dir.clone() }, ep));
    let mut s = core.settings();
    s.folder = dir.join("out");
    // the test pages are drawn at 150 dpi
    s.dpi = 150;
    s.name_pattern = "{dokdatum} {absender} {typ} {betreff}".into();
    core.set_settings(s).unwrap();
    (core, h, dir)
}

fn jpeg(img: &image::RgbImage) -> Vec<u8> {
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 88)
        .encode_image(img)
        .unwrap();
    out
}

/// The test pages `p01.jpg` … `p08.jpg`.
fn pages() -> Vec<image::RgbImage> {
    let fonts = draw::Fonts::load();
    scans::pages(&fonts)
        .into_iter()
        .map(|(_, img)| img)
        .collect()
}

/// Scans `fronts` as one scan, each a sheet with a blank back; returns the scan and the fronts'
/// ids.
async fn scan(core: &Core, h: &FakeHandle, fronts: &[image::RgbImage]) -> (ScanResult, Vec<u64>) {
    let mut s = core.settings();
    s.duplex = true;
    core.set_settings(s).unwrap();
    let (w, hgt) = fronts[0].dimensions();
    let back = image::RgbImage::from_pixel(w, hgt, image::Rgb([246, 246, 244]));
    h.pages(fronts.len() as u32);
    h.images(
        fronts.iter().flat_map(|f| [jpeg(f), jpeg(&back)]).collect(),
        w,
        hgt,
    );
    core.connect().await;
    let r = core.scan(Trigger::Pc).await;
    assert!(r.error.is_none(), "{:?}", r.error);
    assert_eq!(r.pages.len(), fronts.len() * 2);
    let ids = r.pages.iter().step_by(2).map(|p| p.id).collect();
    (r, ids)
}

const INVOICE: &str = "2026-12-08 Musterwerke GmbH Rechnung Nr. RE-2026-0417";

#[tokio::test]
async fn read_again_after_turning_the_page_gives_the_fields() {
    let pages = pages();
    let (core, h, dir) = setup("turn").await;
    let mut s = core.settings();
    // pages are not turned: the invoice upside down reads as nonsense
    s.auto_rotate = false;
    core.set_settings(s).unwrap();
    let upside_down = image::imageops::rotate180(&pages[0]);
    let (_, ids) = scan(&core, &h, &[upside_down]).await;
    let id = ids[0];
    let before = core.review(None, &[id]);
    eprintln!("as scanned: {}", before.name);
    assert_ne!(before.name, INVOICE);
    // turned in the window, then read again
    let seen = AtomicUsize::new(0);
    let v = core
        .read_again(None, &[(id, 180)], None, |done, total| {
            assert!(done <= total && total == 1);
            seen.fetch_add(1, Ordering::SeqCst);
        })
        .unwrap();
    assert!(
        seen.load(Ordering::SeqCst) >= 2,
        "told before and after the page"
    );
    // the date, kind and subject as on the page; the sender's large letters may come out a
    // little differently from the scan's own reading
    eprintln!("read again: {}", v.name);
    assert!(v.name.starts_with("2026-12-08 Muster"), "{}", v.name);
    // the large logo letters of the sender come out differently per text recognition (macOS'
    // Vision takes "Musterwerke" alone, Windows OCR on other machines "Musterw"): only the kind
    // and subject after it are checked exactly
    assert!(v.name.ends_with(" Rechnung Nr. RE-2026-0417"), "{}", v.name);
    assert!(!v.edited);
    // saved with the turn: the file has the name read again
    let path = core
        .save_pdf(&[(id, 180)], None)
        .await
        .unwrap()
        .path
        .unwrap();
    assert_eq!(path.file_stem().unwrap().to_string_lossy(), v.name);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_document_can_be_read_in_another_language() {
    let installed = lectoscan_app::core::ocr_languages().installed;
    let Some(lang) = installed.first() else {
        eprintln!("no text recognition language installed: nothing to test");
        return;
    };
    let pages = pages();
    let (core, h, dir) = setup("language").await;
    let (r, ids) = scan(&core, &h, &pages[..1]).await;
    let id = ids[0];
    let turn = r.pages[0].rotate;
    let v = core
        .read_again(None, &[(id, turn)], Some(&lang.tag), |_, _| {})
        .unwrap();
    assert_eq!(v.language, lang.tag);
    assert_eq!(
        core.review(None, &[id]).language,
        lang.tag,
        "kept with the page"
    );
    // back to the settings' languages
    let v = core
        .read_again(None, &[(id, turn)], None, |_, _| {})
        .unwrap();
    assert_eq!(v.language, "");
    // a language that is no tag is refused
    assert!(
        core.read_again(None, &[(id, turn)], Some("x; y"), |_, _| {})
            .is_err()
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn pages_worth_a_look_are_marked() {
    let pages = pages();
    let (core, h, dir) = setup("marks").await;
    let invoice = pages[0].clone();
    let upside_down = image::imageops::rotate180(&pages[0]);
    let (w, hgt) = invoice.dimensions();
    let dark = image::RgbImage::from_pixel(w, hgt, image::Rgb([25, 25, 28]));
    let (r, _) = scan(&core, &h, &[invoice, upside_down, dark]).await;
    let ids: Vec<u64> = r.pages.iter().map(|p| p.id).collect();
    let all = core.page_marks(&ids);
    eprintln!("{all:?}");
    // the blank backs are the window's to mark (when they stay in)
    assert!(r.pages.iter().skip(1).step_by(2).all(|p| p.blank));
    assert!(all.iter().skip(1).step_by(2).all(|m| m.marks.is_empty()));
    let marks: Vec<_> = all.into_iter().step_by(2).collect();
    let keys = |i: usize| -> Vec<&str> { marks[i].marks.iter().map(|m| m.key).collect() };
    assert!(keys(0).is_empty(), "a plain letter page: {:?}", keys(0));
    assert_eq!(r.pages[2].rotate, 180);
    assert!(keys(1).contains(&"turned"), "{:?}", keys(1));
    assert!(keys(2).contains(&"dark"), "{:?}", keys(2));
    assert!(marks[1].marks.iter().all(|m| !m.text.is_empty()));
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_business_card_shows_its_contact_before_saving() {
    let pages = pages();
    let (core, h, dir) = setup("card").await;
    let mut p = core.settings().active().cloned().unwrap();
    p.name_pattern = "Karte {nr}".into();
    p.card_vcard = true;
    p.ocr = false;
    core.save_profile(p).unwrap();
    // the made-up business card's front
    let card = pages[6].clone();
    let (r, ids) = scan(&core, &h, &[card]).await;
    let id = ids[0];
    let v = core.review(None, &[id]);
    eprintln!("{:?}", v.fields);
    let keys: Vec<&str> = v.fields.iter().map(|f| f.key).collect();
    assert_eq!(keys, ["name", "company", "email", "phone"]);
    let email = &v.fields[2];
    assert!(email.read.contains('@'), "{email:?}");
    // corrected and saved: the contact has the correction
    let mut values = std::collections::BTreeMap::new();
    values.insert("name".to_owned(), "Erika Beispiel".to_owned());
    core.review_set(None, &[id], &values).unwrap();
    core.save_pdf(&[(id, r.pages[0].rotate)], None)
        .await
        .unwrap();
    let vcf = std::fs::read_dir(dir.join("out"))
        .unwrap()
        .filter_map(Result::ok)
        .map(|e| e.path())
        .find(|p| p.extension().is_some_and(|x| x == "vcf"))
        .expect("contact");
    let text = std::fs::read_to_string(vcf).unwrap();
    assert!(text.contains("FN:Erika Beispiel"), "{text}");
    assert!(text.contains(&email.read), "{text}");
    let _ = std::fs::remove_dir_all(&dir);
}
