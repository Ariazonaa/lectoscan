//! Splitting a stack into several PDFs, end to end with the test scanner: separator sheets
//! (blank on both sides, or with the separator QR code), every sheet, every few pages. The
//! pages are made-up A6 sheets at 300 dpi.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use lectoscan_app::core::{AppDirs, Core, save_order};
use lectoscan_app::profiles::{Format, Split};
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

const W: u32 = 1240;
const H: u32 = 1748;

/// A core talking to the test scanner; the active profile splits as `split` says (with
/// `per_part` pages for [`Split::Pages`]) and names its files `Scan {nr}`.
async fn setup(name: &str, split: Split, per_part: u16) -> (Arc<Core>, FakeHandle, PathBuf) {
    let dir = std::env::temp_dir().join(format!("lectoscan-split-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("identity.json"), IDENTITY).unwrap();
    let (ep, h) = FakeScanner::start().await;
    let core = Arc::new(Core::with_endpoint(AppDirs { base: dir.clone() }, ep));
    let mut p = core.settings().active().cloned().unwrap();
    p.folder = dir.join("out");
    p.name_pattern = "Scan {nr}".into();
    p.ocr = false;
    p.split = split;
    p.split_pages = per_part;
    core.save_profile(p).unwrap();
    (core, h, dir)
}

fn jpeg(img: &image::GrayImage) -> Vec<u8> {
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 85)
        .encode_image(img)
        .unwrap();
    out
}

/// A sheet side: white paper, with `text` some lines of dark print.
fn side(text: bool) -> Vec<u8> {
    jpeg(&image::GrayImage::from_fn(W, H, |x, y| {
        let shade = 240 + ((x / 40 + y / 60) % 9) as u8;
        let print = text && (200..1000).contains(&x) && y > 300 && y < 900 && (y / 18) % 3 == 0;
        image::Luma([if print { 30 } else { shade }])
    }))
}

/// A sheet side with the QR code of `text` (modules of 1 mm) and a line of print above it.
fn code_side(text: &str) -> Vec<u8> {
    let code = qrcode::QrCode::new(text.as_bytes()).unwrap();
    let n = code.width() as u32;
    let colors = code.to_colors();
    let (left, top, module) = (300, 600, 12);
    jpeg(&image::GrayImage::from_fn(W, H, |x, y| {
        let (cx, cy) = (x.wrapping_sub(left) / module, y.wrapping_sub(top) / module);
        let dark = if cx < n && cy < n {
            colors[(cy * n + cx) as usize] == qrcode::Color::Dark
        } else {
            (200..1000).contains(&x) && (300..318).contains(&y)
        };
        image::Luma([if dark { 25 } else { 242 }])
    }))
}

/// A sheet side with a PATCHT barcode (Code 128) as Paperless-ngx's separator sheets have it, and
/// with `text` lines of print below it.
fn patch_side(text: bool) -> Vec<u8> {
    let bars = "2112143131211113232133111313212311132133111131412331112";
    // edges in pixels, 6 for a module: half a millimetre
    let mut edges = vec![280];
    for n in bars.chars().filter_map(|c| c.to_digit(10)) {
        edges.push(edges[edges.len() - 1] + 6 * n);
    }
    jpeg(&image::GrayImage::from_fn(W, H, |x, y| {
        let bar = (500..660).contains(&y) && edges.partition_point(|e| *e <= x) % 2 == 1;
        let print = text && (200..1000).contains(&x) && y > 900 && y < 1500 && (y / 18) % 3 == 0;
        let shade = 240 + ((x / 40 + y / 60) % 9) as u8;
        image::Luma([if bar || print { 30 } else { shade }])
    }))
}

/// Feeds the sheets (front, back) once and scans them;/// Feeds the sheets (front, back) once and scans them; returns the pages kept for saving with
/// blank pages left out, as the windows save them.
async fn scan(core: &Core, h: &FakeHandle, sheets: Vec<(Vec<u8>, Vec<u8>)>) -> Vec<(u64, u16)> {
    h.pages(sheets.len() as u32);
    h.images(sheets.into_iter().flat_map(|(f, b)| [f, b]).collect(), W, H);
    core.connect().await;
    let r = core.scan(Trigger::Pc).await;
    assert!(r.error.is_none(), "{:?}", r.error);
    save_order(&r.pages, true)
}

/// The PDFs in `dir` by name, with their page counts.
fn pdfs(dir: &Path) -> Vec<(String, usize)> {
    let mut out: Vec<(String, usize)> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .filter(|e| e.path().extension().is_some_and(|x| x == "pdf"))
                .map(|e| {
                    let text =
                        String::from_utf8_lossy(&std::fs::read(e.path()).unwrap()).into_owned();
                    let count = text
                        .split("/Count ")
                        .nth(1)
                        .and_then(|r| r.split(|c: char| !c.is_ascii_digit()).next())
                        .and_then(|n| n.parse().ok())
                        .unwrap_or(0);
                    (e.file_name().to_string_lossy().into_owned(), count)
                })
                .collect()
        })
        .unwrap_or_default();
    out.sort();
    out
}

fn ids(order: &[(u64, u16)]) -> Vec<u64> {
    order.iter().map(|(id, _)| *id).collect()
}

#[tokio::test]
async fn a_sheet_blank_on_both_sides_separates_and_is_not_saved() {
    let (core, h, dir) = setup("blank-separator", Split::Separator, 2).await;
    let order = scan(
        &core,
        &h,
        vec![
            (side(true), side(false)),
            (side(true), side(true)),
            (side(false), side(false)),
            (side(true), side(false)),
        ],
    )
    .await;
    // the separator sheet never reaches the window: 6 pages held, blank backs left out
    assert_eq!(core.held_pages(), 6);
    assert_eq!(order.len(), 4);
    assert_eq!(core.part_sizes(&ids(&order)), [3, 1]);
    let saved = core.save_parts(&order, None).await.unwrap();
    assert_eq!(saved.parts.len(), 2);
    assert!(saved.error.is_none());
    assert_eq!(saved.done, ids(&order));
    // each document's pages go with it: after a crash in the middle it is not saved again
    assert_eq!(core.held_pages(), 2, "only the blank backs left out");
    let out = dir.join("out");
    assert_eq!(
        pdfs(&out),
        [("Scan 1.pdf".to_owned(), 3), ("Scan 2.pdf".to_owned(), 1)]
    );
    assert_eq!(saved.parts[1].path, Some(out.join("Scan 2.pdf")));
    assert!(
        core.log()
            .lines()
            .iter()
            .any(|l| l
                .contains("separator sheets: 1, 0 of them naming the next document; 2 documents")),
        "{:?}",
        core.log().lines()
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_single_blank_back_side_does_not_split() {
    let (core, h, dir) = setup("blank-back", Split::Separator, 2).await;
    let order = scan(
        &core,
        &h,
        vec![(side(true), side(false)), (side(true), side(true))],
    )
    .await;
    assert_eq!(core.part_sizes(&ids(&order)), [3]);
    let saved = core.save_parts(&order, Some("Brief")).await.unwrap();
    assert_eq!(saved.parts.len(), 1);
    assert_eq!(pdfs(&dir.join("out")), [("Brief.pdf".to_owned(), 3)]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_separator_code_separates_and_names_the_next_document() {
    let (core, h, dir) = setup("code-separator", Split::Separator, 2).await;
    let order = scan(
        &core,
        &h,
        vec![
            (side(true), side(false)),
            // printed on both sides: still a separator, and not saved
            (code_side("LECTOSCAN-SPLIT:Steuer 2026/Belege"), side(true)),
            (side(true), side(true)),
            // the separator sheet of docs/separator-sheet.pdf, upside down in the stack
            (side(false), code_side("LECTOSCAN-SPLIT")),
            (side(true), side(false)),
            // a payment code on an invoice is no separator
            (
                code_side("BCD\n002\n1\nSCT\n\nMusterwerke GmbH"),
                side(false),
            ),
        ],
    )
    .await;
    assert_eq!(core.held_pages(), 8);
    assert_eq!(core.part_sizes(&ids(&order)), [1, 2, 2]);
    let saved = core.save_parts(&order, None).await.unwrap();
    assert_eq!(saved.parts.len(), 3);
    assert_eq!(
        pdfs(&dir.join("out")),
        [
            ("Scan 1.pdf".to_owned(), 1),
            ("Scan 2.pdf".to_owned(), 2),
            ("Steuer 2026 - Belege.pdf".to_owned(), 2),
        ]
    );
    // the name stays out of the log
    let log = core.log().lines().join("\n");
    assert!(!log.contains("Steuer"), "{log}");
    assert!(log.contains("separator sheets: 2, 1 of them naming the next document; 3 documents"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn every_sheet_becomes_a_pdf_of_its_own() {
    let (core, h, dir) = setup("every-sheet", Split::Sheet, 2).await;
    let order = scan(
        &core,
        &h,
        vec![
            (side(true), side(true)),
            (side(true), side(false)),
            (side(true), side(true)),
        ],
    )
    .await;
    assert_eq!(core.part_sizes(&ids(&order)), [2, 1, 2]);
    // a typed name is numbered
    let saved = core.save_parts(&order, Some("Belege.pdf")).await.unwrap();
    assert_eq!(saved.parts.len(), 3);
    assert_eq!(
        pdfs(&dir.join("out")),
        [
            ("Belege_01.pdf".to_owned(), 2),
            ("Belege_02.pdf".to_owned(), 1),
            ("Belege_03.pdf".to_owned(), 2),
        ]
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn every_few_pages_make_a_pdf_and_nr_counts_per_document() {
    let (core, h, dir) = setup("every-pages", Split::Pages, 3).await;
    let out = dir.join("out");
    std::fs::create_dir_all(&out).unwrap();
    std::fs::write(out.join("Scan 2.pdf"), b"older").unwrap();
    let order = scan(
        &core,
        &h,
        vec![
            (side(true), side(true)),
            (side(true), side(true)),
            (side(true), side(true)),
            (side(true), side(true)),
        ],
    )
    .await;
    assert_eq!(core.part_sizes(&ids(&order)), [3, 3, 2]);
    // the suggestion shown is the first document's name: each document gets its own
    let suggested = core.suggested_name(&ids(&order));
    assert_eq!(suggested, "Scan 1");
    let saved = core.save_parts(&order, Some(&suggested)).await.unwrap();
    assert_eq!(saved.parts.len(), 3);
    let mut names: Vec<String> = pdfs(&out).into_iter().map(|(n, _)| n).collect();
    names.retain(|n| n != "Scan 2.pdf");
    assert_eq!(names, ["Scan 1.pdf", "Scan 3.pdf", "Scan 4.pdf"]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn profiles_without_splitting_and_jpeg_profiles_save_one_document() {
    let (core, h, dir) = setup("no-split", Split::Off, 1).await;
    let order = scan(
        &core,
        &h,
        vec![(side(true), side(false)), (side(false), side(false))],
    )
    .await;
    // without splitting a blank sheet is an ordinary blank page, left out
    assert_eq!(core.held_pages(), 4);
    assert_eq!(core.part_sizes(&ids(&order)), [1]);
    let mut p = core.settings().active().cloned().unwrap();
    p.split = Split::Sheet;
    p.format = Format::Jpeg;
    assert_eq!(core.part_sizes_for(&p, &ids(&order)), [1]);
    p.format = Format::Pdf;
    assert_eq!(core.part_sizes_for(&p, &[]), Vec::<usize>::new());
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_failed_document_keeps_its_pages_and_the_saved_ones_stay_saved() {
    let (core, h, dir) = setup("partly", Split::Sheet, 2).await;
    let order = scan(
        &core,
        &h,
        vec![(side(true), side(true)), (side(true), side(true))],
    )
    .await;
    // the second document's name and all its fallbacks are taken
    let out = dir.join("out");
    std::fs::create_dir_all(&out).unwrap();
    std::fs::write(out.join("Post_02.pdf"), b"x").unwrap();
    for n in 2..1000 {
        std::fs::write(out.join(format!("Post_02-{n}.pdf")), b"x").unwrap();
    }
    let saved = core.save_parts(&order, Some("Post")).await.unwrap();
    assert_eq!(saved.parts.len(), 1);
    assert_eq!(saved.done, ids(&order[..2]));
    let error = saved.error.unwrap();
    assert!(error.contains('1') && error.contains('2'), "{error}");
    assert!(out.join("Post_01.pdf").is_file());
    // the second document's pages are still there: saving them again works
    std::fs::remove_file(out.join("Post_02.pdf")).unwrap();
    core.discard(&saved.done);
    let again = core.save_parts(&order[2..], Some("Post_02")).await.unwrap();
    assert!(again.error.is_none());
    assert_eq!(again.parts[0].path, Some(out.join("Post_02.pdf")));
    core.discard(&again.done);
    assert_eq!(core.held_pages(), 0);
    // nothing saved at all: an error, as without splitting
    let blocked = dir.join("blocker");
    std::fs::write(&blocked, b"file, not a folder").unwrap();
    let mut s = core.settings();
    s.folder = blocked.join("sub");
    core.set_settings(s).unwrap();
    let order = scan(
        &core,
        &h,
        vec![(side(true), side(true)), (side(true), side(true))],
    )
    .await;
    assert!(core.save_parts(&order, None).await.is_err());
    assert_eq!(core.held_pages(), 4, "all pages stay");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn more_pages_scanned_into_the_window_continue_the_document() {
    let (core, h, dir) = setup("continue", Split::Separator, 2).await;
    let first = scan(&core, &h, vec![(side(true), side(true))]).await;
    let more = scan(&core, &h, vec![(side(true), side(false))]).await;
    let all: Vec<u64> = ids(&first).into_iter().chain(ids(&more)).collect();
    assert_eq!(core.part_sizes(&all), [3]);
    // a scan that starts with a separator sheet starts a new document
    let next = scan(
        &core,
        &h,
        vec![(side(false), side(false)), (side(true), side(false))],
    )
    .await;
    let all: Vec<u64> = all.into_iter().chain(ids(&next)).collect();
    assert_eq!(core.part_sizes(&all), [3, 1]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_split_stack_that_was_not_saved_is_split_again_after_a_crash() {
    let (core, _h, dir) = setup("crash", Split::Separator, 2).await;
    drop(core);
    let start = async || {
        let (ep, h) = FakeScanner::start().await;
        let dirs = AppDirs { base: dir.clone() };
        (Core::with_endpoint(dirs, ep).with_rescue(), h)
    };
    let (core, h) = start().await;
    let order = scan(
        &core,
        &h,
        vec![
            (side(true), side(false)),
            (code_side("LECTOSCAN-SPLIT:Belege"), side(false)),
            (side(true), side(true)),
            (side(false), side(false)),
        ],
    )
    .await;
    assert_eq!(core.part_sizes(&ids(&order)), [1, 2]);
    drop(core);

    let (core, _h) = start().await;
    let r = core.rescue_open();
    let order = save_order(&r.pages, true);
    assert_eq!(core.part_sizes(&ids(&order)), [1, 2]);
    core.save_parts(&order, None).await.unwrap();
    assert_eq!(
        pdfs(&dir.join("out")),
        [("Belege.pdf".to_owned(), 2), ("Scan 1.pdf".to_owned(), 1)]
    );
    // the separator sheets go with the pages
    core.discard(&r.pages.iter().map(|p| p.id).collect::<Vec<_>>());
    drop(core);
    let (core, _h) = start().await;
    assert_eq!(core.rescue_info().pages, 0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn sheets_of_other_programs_separate_and_a_page_with_content_is_never_lost() {
    let (core, h, dir) = setup("patch", Split::Separator, 2).await;
    let order = scan(
        &core,
        &h,
        vec![
            (side(true), side(false)),
            (patch_side(false), side(false)),
            (side(true), side(false)),
            // the code stands on a page somebody wants to read
            (patch_side(true), side(false)),
            // its back is an old letter
            (patch_side(false), side(true)),
            (side(true), side(false)),
        ],
    )
    .await;
    assert_eq!(core.part_sizes(&ids(&order)), [1, 2, 2]);
    let saved = core.save_parts(&order, None).await.unwrap();
    assert_eq!(saved.parts.len(), 3);
    let log = core.log().lines().join("\n");
    assert!(log.contains("2 with PATCHT or Patch T"), "{log}");
    // a profile that does not split at them does not look for them
    let mut p = core.settings().active().cloned().unwrap();
    p.split = Split::Off;
    core.save_profile(p).unwrap();
    let order = scan(&core, &h, vec![(patch_side(false), side(false))]).await;
    assert_eq!(order.len(), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_save_that_waited_uses_the_settings_it_was_asked_with() {
    let (core, h, dir) = setup("switched", Split::Sheet, 2).await;
    let sheets = vec![(side(true), side(false)), (side(true), side(false))];
    let order = scan(&core, &h, sheets).await;
    let then = core.settings();
    // the Scan button chose another profile meanwhile
    let other = then
        .profiles
        .iter()
        .find(|p| p.id != then.profile && !p.automatic);
    core.select_profile(&other.unwrap().id.clone()).unwrap();
    let saved = core
        .save_parts_with(&then, &order, None, None)
        .await
        .unwrap();
    assert_eq!(saved.parts.len(), 2, "split as asked");
    assert_eq!(pdfs(&dir.join("out")).len(), 2, "and into its folder");
    let _ = std::fs::remove_dir_all(&dir);
}
