//! File names from the document's own text, end to end: the made-up test pages (the test page
//! generator's invoice and till receipt) come through the test scanner, are cut, turned and read
//! like real scans, and the name comes from what the first page says. Windows and macOS only,
//! like the other tests that need text recognition here (their own text recognition is always
//! there).
#![cfg(any(windows, target_os = "macos"))]

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use lectoscan_app::core::{AppDirs, Core};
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
    let dir = std::env::temp_dir().join(format!("lectoscan-docname-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("identity.json"), IDENTITY).unwrap();
    let (ep, h) = FakeScanner::start().await;
    let core = Arc::new(Core::with_endpoint(AppDirs { base: dir.clone() }, ep));
    let mut s = core.settings();
    s.folder = dir.join("out");
    // the test pages are drawn at 150 dpi
    s.dpi = 150;
    core.set_settings(s).unwrap();
    (core, h, dir)
}

/// The test pages `p01.jpg` … `p08.jpg` as JPEGs, with their size.
fn pages() -> Vec<(Vec<u8>, u32, u32)> {
    let fonts = draw::Fonts::load();
    scans::pages(&fonts)
        .into_iter()
        .map(|(_, img)| {
            let mut out = Vec::new();
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 88)
                .encode_image(&img)
                .unwrap();
            (out, img.width(), img.height())
        })
        .collect()
}

/// Scans one sheet, `front` and `back`; returns the page ids.
async fn scan_sheet(
    core: &Core,
    h: &FakeHandle,
    front: &(Vec<u8>, u32, u32),
    back: &(Vec<u8>, u32, u32),
) -> Vec<u64> {
    h.pages(1);
    h.images(vec![front.0.clone(), back.0.clone()], front.1, front.2);
    core.connect().await;
    let start = Instant::now();
    let r = core.scan(Trigger::Pc).await;
    eprintln!(
        "scan and preparation: {:.2} s",
        start.elapsed().as_secs_f64()
    );
    assert!(r.error.is_none(), "{:?}", r.error);
    r.pages.iter().map(|p| p.id).collect()
}

#[tokio::test]
async fn the_invoice_is_named_after_its_date_sender_kind_and_subject() {
    let pages = pages();
    let (core, h, dir) = setup("invoice").await;
    let mut s = core.settings();
    s.name_pattern = "{dokdatum} {absender} {typ} {betreff}".into();
    core.set_settings(s).unwrap();
    let ids = scan_sheet(&core, &h, &pages[0], &pages[1]).await;
    let name = core.suggested_name(&ids);
    eprintln!("invoice: {name}");
    assert_eq!(
        name,
        "2026-12-08 Musterwerke GmbH Rechnung Nr. RE-2026-0417"
    );
    // saved without a name typed, the file gets the same one
    let path = core
        .save_pdf(&[(ids[0], 0)], None)
        .await
        .unwrap()
        .path
        .unwrap();
    assert_eq!(path, dir.join("out").join(format!("{name}.pdf")));
    // a page without the first one of the scan: nothing from the document, the scan date
    let other = core.suggested_name(&ids[1..]);
    assert!(other.starts_with("20"), "{other}");
    assert_ne!(other, name);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn the_receipt_is_named_after_the_shop_also_without_turning_pages() {
    let pages = pages();
    let (core, h, dir) = setup("receipt").await;
    let mut s = core.settings();
    s.name_pattern = "{docdate} {sender} {type} {subject}".into();
    // no orientation: the first page is read for its text alone
    s.auto_rotate = false;
    core.set_settings(s).unwrap();
    let ids = scan_sheet(&core, &h, &pages[4], &pages[5]).await;
    let name = core.suggested_name(&ids);
    eprintln!("receipt: {name}");
    assert_eq!(name, "2026-12-12 Bäckerei Musterkorn Beleg");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn patterns_without_document_text_stay_as_they_were() {
    let pages = pages();
    let (core, h, dir) = setup("plain").await;
    let mut s = core.settings();
    s.name_pattern = "Scan {nr}".into();
    core.set_settings(s).unwrap();
    let ids = scan_sheet(&core, &h, &pages[0], &pages[1]).await;
    assert_eq!(core.suggested_name(&ids), "Scan 1");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn each_document_of_a_split_stack_is_named_after_its_own_first_page() {
    let pages = pages();
    let (core, h, dir) = setup("split").await;
    let mut p = core.settings().active().cloned().unwrap();
    p.name_pattern = "{docdate} {sender} {type}".into();
    p.split = lectoscan_app::profiles::Split::Separator;
    p.ocr = false;
    core.save_profile(p).unwrap();
    // the two-page invoice, a sheet blank on both sides, the till receipt
    let sheets = [(0, 1), (2, 3), (1, 3), (4, 5)];
    h.pages(sheets.len() as u32);
    h.images(
        sheets
            .iter()
            .flat_map(|(f, b)| [pages[*f].0.clone(), pages[*b].0.clone()])
            .collect(),
        pages[0].1,
        pages[0].2,
    );
    core.connect().await;
    let r = core.scan(Trigger::Pc).await;
    assert!(r.error.is_none(), "{:?}", r.error);
    assert_eq!(r.pages.len(), 6, "the separator sheet is left out");
    let order = lectoscan_app::core::save_order(&r.pages, true);
    let ids: Vec<u64> = order.iter().map(|(id, _)| *id).collect();
    assert_eq!(core.part_sizes(&ids), [2, 1]);
    let name = core.suggested_name(&ids);
    let saved = core.save_parts(&order, Some(&name)).await.unwrap();
    let names: Vec<String> = saved
        .parts
        .iter()
        .map(|s| {
            s.path
                .as_ref()
                .unwrap()
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    eprintln!("split: {names:?}");
    assert_eq!(
        names,
        [
            "2026-12-08 Musterwerke GmbH Rechnung.pdf",
            "2026-12-12 Bäckerei Musterkorn Beleg.pdf"
        ]
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// The XMP packet of a PDF/A file (not compressed, so it reads as text).
fn xmp(pdf: &[u8]) -> String {
    let text = String::from_utf8_lossy(pdf);
    let start = text.find("<x:xmpmeta").expect("XMP");
    let end = text[start..].find("</x:xmpmeta>").expect("XMP end") + start;
    text[start..end].to_owned()
}

#[tokio::test]
async fn the_pdf_says_what_the_document_says_about_itself() {
    let pages = pages();
    let (core, h, dir) = setup("metadata").await;
    let mut s = core.settings();
    s.name_pattern = "Brief {nr}".into();
    core.set_settings(s).unwrap();
    let profile = core.settings().active().cloned().unwrap();
    assert!(profile.pdf_metadata, "on by default");
    let ids = scan_sheet(&core, &h, &pages[0], &pages[1]).await;
    let path = core
        .save_pdf(&[(ids[0], 0)], None)
        .await
        .unwrap()
        .path
        .unwrap();
    let x = xmp(&std::fs::read(&path).unwrap());
    eprintln!("{x}");
    for want in [
        "<rdf:li xml:lang=\"x-default\">Rechnung Musterwerke GmbH</rdf:li>",
        "<dc:creator><rdf:Seq><rdf:li>Musterwerke GmbH</rdf:li></rdf:Seq></dc:creator>",
        "<dc:description><rdf:Alt><rdf:li xml:lang=\"x-default\">Rechnung Nr. RE-2026-0417</rdf:li>",
        &format!(
            "<pdf:Keywords>Rechnung, {}, 2026-12-08</pdf:Keywords>",
            profile.name
        ),
        "<lectoscan:docdate>2026-12-08</lectoscan:docdate>",
    ] {
        assert!(x.contains(want), "{want}");
    }
    // switched off for the profile: the file name as title, nothing from the document
    let mut p = profile.clone();
    p.pdf_metadata = false;
    core.save_profile(p).unwrap();
    let path = core
        .save_pdf(&[(ids[0], 0)], None)
        .await
        .unwrap()
        .path
        .unwrap();
    let x = xmp(&std::fs::read(&path).unwrap());
    let stem = path.file_stem().unwrap().to_string_lossy().into_owned();
    assert!(
        x.contains(&format!("<rdf:li xml:lang=\"x-default\">{stem}</rdf:li>")),
        "{x}"
    );
    for absent in [
        "Musterwerke",
        "dc:creator",
        "pdf:Keywords",
        "lectoscan:docdate",
    ] {
        assert!(!x.contains(absent), "{absent} in {x}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}
