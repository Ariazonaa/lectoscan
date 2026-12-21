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
        "<dc:date><rdf:Seq><rdf:li>2026-12-08</rdf:li></rdf:Seq></dc:date>",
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
    for absent in ["Musterwerke", "dc:creator", "pdf:Keywords", "dc:date"] {
        assert!(!x.contains(absent), "{absent} in {x}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A made-up card of 158 x 107 mm lying lengthwise (landscape) at 300 dpi: a headline, a sender
/// with address, phone and e-mail, a place and date. Drawn with the test page generator's fonts,
/// then laid onto the light feeder turned by 1 degree, not against the paper guides, with the
/// dark band of the backing under its trailing edge. `text` false: its blank back.
fn landscape_card(fonts: &draw::Fonts, text: bool) -> (Vec<u8>, u32, u32) {
    use draw::{Anchor, Canvas, Face};
    let mm = |v: f32| (v * 300.0 / 25.4).round();
    let pt = |v: f32| v * 300.0 / 72.0;
    let (w, h) = (mm(158.0), mm(107.0));
    let mut c = Canvas::new(w as u32, h as u32, [250, 249, 246]);
    if text {
        let ink = [30, 31, 36];
        let bold = |s: f32| Face::new(&fonts.bold, pt(s));
        let sans = |s: f32| Face::new(&fonts.regular, pt(s));
        c.text(
            mm(10.0),
            mm(10.0),
            "Einladung zum Sommerfest",
            bold(20.0),
            ink,
            Anchor::LeftTop,
        );
        let mut y = mm(32.0);
        for line in [
            "Musterwerke GmbH",
            "Lena Beispiel",
            "Beispielstraße 12",
            "12345 Musterstadt",
            "Telefon 0123 456789-21",
            "lena.beispiel@musterwerke.example",
        ] {
            c.text(mm(10.0), y, line, sans(10.0), ink, Anchor::LeftTop);
            y += pt(14.0);
        }
        c.text(
            w - mm(10.0),
            mm(32.0),
            "Musterstadt, 14.11.2026",
            sans(10.0),
            ink,
            Anchor::RightTop,
        );
    }
    let card = c.img;
    let (iw, ih) = (2608u32, (h + 240.0) as u32);
    let (cx, cy) = (1230.0f32, 110.0 + h / 2.0);
    let (s, co) = 1.0f32.to_radians().sin_cos();
    let img = image::RgbImage::from_fn(iw, ih, |x, y| {
        let (dx, dy) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
        let u = dx * co + dy * s + w / 2.0;
        let v = -dx * s + dy * co + h / 2.0;
        let feeder = 237.0 + 4.0 * x as f32 / iw as f32;
        let g = if (0.0..w).contains(&u) && (0.0..h).contains(&v) {
            let p = card.get_pixel(u as u32, v as u32).0;
            return image::Rgb(p);
        } else if (-4.0..w + 4.0).contains(&u) && (h..h + 18.0).contains(&v) {
            72.0
        } else if (0.0..h).contains(&v) && (-28.0..0.0).contains(&u) {
            feeder - 43.0 * (28.0 + u) / 28.0
        } else if (0.0..h).contains(&v) && (w..w + 30.0).contains(&u) {
            205.0 + 36.0 * (u - w) / 30.0
        } else {
            feeder
        };
        let g = g.round() as u8;
        image::Rgb([g, g, g])
    });
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 88)
        .encode_image(&img)
        .unwrap();
    (out, iw, ih)
}

/// The log's line about the file name from the first page of the last scan.
fn name_log(core: &Core) -> Vec<String> {
    core.log()
        .lines()
        .into_iter()
        .filter(|l| l.contains("file name from the document"))
        .collect()
}

#[tokio::test]
async fn a_small_landscape_card_gives_its_text_for_the_name_from_either_side() {
    // a card printed on one side only, fed either way round: with its text on the back of the
    // sheet the front is blank (and left out), the name comes from the back
    let fonts = draw::Fonts::load();
    let card = landscape_card(&fonts, true);
    let back = landscape_card(&fonts, false);
    for (what, front, rear) in [
        ("text in front", &card, &back),
        ("text on the back", &back, &card),
    ] {
        let (core, h, dir) = setup(&what.replace(' ', "-")).await;
        let mut s = core.settings();
        s.dpi = 300;
        s.name_pattern = "{dokdatum} {absender}".into();
        core.set_settings(s).unwrap();
        let ids = scan_sheet(&core, &h, front, rear).await;
        let name = core.suggested_name(&ids);
        let log = name_log(&core);
        eprintln!("{what}: {name} {log:?}");
        assert!(name.starts_with("2026-11-14 "), "{what}: {name}");
        assert_eq!(log.len(), 1, "{what}: {log:?}");
        assert!(log[0].contains("date"), "{what}: {log:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
