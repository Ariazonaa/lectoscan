//! A profile's file size and high compression: the normal size keeps the pages' JPEGs as they
//! are, a smaller size encodes them again, high compression writes print as layers (a CCITT
//! mask as soft mask over a small background), also in a PDF with a password.

use std::path::PathBuf;
use std::sync::Arc;

use lectoscan_app::core::{AppDirs, Core};
use lectoscan_app::i18n::{Lang, set_language};
use lectoscan_app::profiles::{FileSize, PdfProtection, Profile};
use lectoscan_app::secrets::{MemoryStore, SecretStore};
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

fn temp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("lectoscan-mrc-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A core with a fake scanner saving into `<dir>/out`, without cropping, cleaning, turning and
/// text recognition (fast).
async fn setup(name: &str) -> (Arc<Core>, FakeHandle) {
    set_language(Lang::De);
    let dir = temp(name);
    std::fs::write(dir.join("identity.json"), IDENTITY).unwrap();
    let (ep, h) = FakeScanner::start().await;
    let core = Arc::new(
        Core::with_endpoint(AppDirs { base: dir.clone() }, ep)
            .with_secret_store(Arc::new(MemoryStore::default()) as Arc<dyn SecretStore>),
    );
    let mut s = core.settings();
    s.folder = dir.join("out");
    s.crop = false;
    s.auto_rotate = false;
    s.ocr = false;
    core.set_settings(s).unwrap();
    let mut p = core.settings().active().unwrap().clone();
    p.clean_background = Some(false);
    core.save_profile(p).unwrap();
    (core, h)
}

/// A made-up letter page (300 dpi, 100 x 140 mm): lines of dark "words" and a blue stroke on
/// slightly noisy paper.
fn letter() -> Vec<u8> {
    let img = image::RgbImage::from_fn(1181, 1654, |x, y| {
        let line = (150..1400).contains(&y) && (y / 30) % 2 == 0 && (y % 30) < 12;
        let word = (100..1080).contains(&x) && (x / 70) % 6 != 5 && x % 9 < 5;
        let stroke = (1500..1508).contains(&y) && (150..700).contains(&x);
        if line && word {
            image::Rgb([30, 30, 34])
        } else if stroke {
            image::Rgb([30, 50, 170])
        } else {
            let n = ((x * 7 + y * 13) % 5) as u8;
            image::Rgb([248 - n, 247 - n, 243 - n])
        }
    });
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 85)
        .encode_image(&img)
        .unwrap();
    out
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

/// Scans one page with the active profile set as `change` says and saves it; the PDF.
async fn saved(name: &str, change: impl Fn(&mut Profile)) -> (Vec<u8>, Vec<u8>) {
    let (core, h) = setup(name).await;
    let mut p = core.settings().active().unwrap().clone();
    // the front only: one page in the PDF
    p.duplex = false;
    change(&mut p);
    if p.pdf_protection == PdfProtection::Password {
        core.save_profile_with(p, Some("Probe 4711")).unwrap();
    } else {
        core.save_profile(p).unwrap();
    }
    let page = letter();
    h.pages(1);
    h.images(vec![page.clone()], 1181, 1654);
    core.connect().await;
    let r = core.scan(Trigger::Pc).await;
    assert!(r.error.is_none(), "{:?}", r.error);
    let order: Vec<(u64, u16)> = r.pages.iter().map(|p| (p.id, 0)).collect();
    let path = core
        .save_pdf(&order, Some(name))
        .await
        .unwrap()
        .path
        .unwrap();
    (std::fs::read(path).unwrap(), page)
}

#[tokio::test]
async fn the_normal_size_keeps_the_scanners_jpeg() {
    let (pdf, page) = saved("normal", |_| {}).await;
    assert!(contains(&pdf, &page));
    assert!(!contains(&pdf, b"/SMask"));
}

#[tokio::test]
async fn the_smallest_size_encodes_the_page_again() {
    let (pdf, page) = saved("smallest", |p| p.file_size = FileSize::Smallest).await;
    assert!(!contains(&pdf, &page));
    assert!(pdf.len() < page.len(), "{} vs {}", pdf.len(), page.len());
    assert!(contains(&pdf, b"/Filter /DCTDecode"));
    assert!(!contains(&pdf, b"/SMask"));
}

#[tokio::test]
async fn high_compression_writes_print_as_layers() {
    let (pdf, page) = saved("mrc", |p| p.high_compression = true).await;
    assert!(contains(&pdf, b"/SMask"));
    assert!(contains(&pdf, b"/Decode [1 0] /Filter /CCITTFaxDecode"));
    assert!(contains(&pdf, b"<pdfaid:part>2</pdfaid:part>"));
    assert!(
        pdf.len() * 3 < page.len(),
        "{} vs {}",
        pdf.len(),
        page.len()
    );
}

#[tokio::test]
async fn high_compression_works_with_a_password() {
    let (pdf, page) = saved("mrc-locked", |p| {
        p.high_compression = true;
        p.pdf_protection = PdfProtection::Password;
    })
    .await;
    assert!(contains(&pdf, b"/Encrypt"));
    // the image dictionaries stay readable, their data is encrypted
    assert!(contains(&pdf, b"/SMask"));
    assert!(
        pdf.len() * 3 < page.len(),
        "{} vs {}",
        pdf.len(),
        page.len()
    );
}
