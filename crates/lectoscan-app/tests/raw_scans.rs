//! Raw scans kept after saving, end to end with the test scanner: off by default, a document
//! worked on again from them, and everything that deletes them. The pages are made up.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use image::{Rgb, RgbImage};
use lectoscan_app::core::{AppDirs, Core, save_order};
use lectoscan_app::diag::Environment;
use lectoscan_app::profiles::{ColorMode, Format};
use lectoscan_app::raw_scans::DIR;
use lectoscan_app::settings::Settings;
use lectoscan_doc::edit::Frame;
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

const W: u32 = 1400;
const H: u32 = 1900;

/// A core of the desktop app at the test scanner; its profile saves colour JPEGs, so the tests
/// can look at them.
async fn setup(name: &str) -> (Arc<Core>, FakeHandle, PathBuf) {
    let dir = std::env::temp_dir().join(format!("lectoscan-raws-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("identity.json"), IDENTITY).unwrap();
    let (ep, h) = FakeScanner::start().await;
    let core = Core::with_endpoint(AppDirs { base: dir.clone() }, ep).with_raw_scans();
    let mut p = core.settings().active().cloned().unwrap();
    p.folder = dir.join("out");
    p.name_pattern = "Scan {nr}".into();
    p.ocr = false;
    p.auto_rotate = false;
    p.crop = true;
    p.dpi = 300;
    p.color = ColorMode::Color;
    p.format = Format::Jpeg;
    p.duplex = false;
    core.save_profile(p).unwrap();
    (Arc::new(core), h, dir)
}

fn change(core: &Core, f: impl FnOnce(&mut Settings)) {
    let mut s = core.settings();
    f(&mut s);
    core.set_settings(s).unwrap();
}

/// An A6 sheet on the grey feeder with a square in `mark` and some print.
fn sheet(mark: [u8; 3]) -> Vec<u8> {
    let img = RgbImage::from_fn(W, H, |x, y| {
        let (u, v) = (x as i64 - 80, y as i64 - 76);
        if !(0..1240).contains(&u) || !(0..1748).contains(&v) {
            Rgb([236, 236, 236])
        } else if u < 3 || v < 3 || u > 1236 || v > 1744 {
            Rgb([185, 185, 185])
        } else if (400..600).contains(&u) && (400..600).contains(&v) {
            Rgb(mark)
        } else if (150..1100).contains(&u) && (800..1400).contains(&v) && (v / 18) % 3 == 0 {
            Rgb([30, 30, 30])
        } else {
            Rgb([250, 250, 250])
        }
    });
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90)
        .encode_image(&img)
        .unwrap();
    out
}

const BLUE: [u8; 3] = [20, 40, 200];
const RED: [u8; 3] = [200, 30, 30];

/// Scans a sheet per mark; returns the pages to save.
async fn scan(core: &Core, h: &FakeHandle, marks: &[[u8; 3]]) -> Vec<(u64, u16)> {
    h.pages(marks.len() as u32);
    // both sides are asked for, the back is not kept
    let sides = marks.iter().flat_map(|m| [sheet(*m), sheet(*m)]).collect();
    h.images(sides, W, H);
    core.connect().await;
    let r = core.scan(Trigger::Pc).await;
    assert!(r.error.is_none(), "{:?}", r.error);
    save_order(&r.pages, true)
}

/// Scans and saves a document; returns its id in the list.
async fn saved(core: &Core, h: &FakeHandle, marks: &[[u8; 3]]) -> u64 {
    let order = scan(core, h, marks).await;
    core.save_pdf(&order, None).await.unwrap();
    core.discard(&order.iter().map(|(id, _)| *id).collect::<Vec<_>>());
    core.recent_entries()[0].id
}

fn raw_folders(dir: &Path) -> usize {
    std::fs::read_dir(dir.join(DIR)).map_or(0, Iterator::count)
}

/// The colour in the middle of the mark of the held page `id`, cut to the sheet.
fn mark(core: &Core, id: u64) -> [u8; 3] {
    let img = image::load_from_memory(&core.page_jpeg(id).unwrap())
        .unwrap()
        .to_rgb8();
    assert!(img.width().abs_diff(1240) < 20, "{}", img.width());
    img.get_pixel(500, 500).0
}

fn near(a: [u8; 3], b: [u8; 3]) -> bool {
    a.iter().zip(b).all(|(x, y)| x.abs_diff(y) < 40)
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_kept_until_it_is_switched_on() {
    let (core, h, dir) = setup("off").await;
    assert!(!core.settings().raw_keep);
    let id = saved(&core, &h, &[BLUE]).await;
    assert!(!dir.join(DIR).exists());
    assert!(!core.recent()[0].raw);
    assert!(core.recent_again(id).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn without_the_desktop_app_the_setting_keeps_nothing() {
    let (_, h, dir) = setup("service").await;
    let (ep, h2) = FakeScanner::start().await;
    drop(h);
    let core = Core::with_endpoint(AppDirs { base: dir.clone() }, ep);
    change(&core, |s| s.raw_keep = true);
    saved(&core, &h2, &[BLUE]).await;
    assert!(!dir.join(DIR).exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_document_is_worked_on_again_with_another_profile_and_saved_beside_the_first() {
    let (core, h, dir) = setup("again").await;
    change(&core, |s| s.raw_keep = true);
    let mut order = scan(&core, &h, &[BLUE, RED]).await;
    // saved in another order, one page turned
    order.reverse();
    order[1].1 = 90;
    core.save_pdf(&order, Some("Brief")).await.unwrap();
    core.discard(&order.iter().map(|(id, _)| *id).collect::<Vec<_>>());
    assert_eq!(core.held_pages(), 0);
    let entry = &core.recent()[0];
    assert!(entry.raw);
    let first = std::fs::read(&entry.entry.files[0]).unwrap();

    let again = core.recent_again(entry.entry.id).unwrap();
    assert_eq!(again.iter().map(|p| p.rotate).collect::<Vec<_>>(), [0, 90]);
    assert!(near(mark(&core, again[0].id), RED) && near(mark(&core, again[1].id), BLUE));
    // cut from the whole scan
    let f = core.page_frame(again[0].id).unwrap();
    assert_eq!((f.width, f.height, f.automatic), (W, H, true));

    // the same in grey: the profile chosen now decides
    core.discard(&again.iter().map(|p| p.id).collect::<Vec<_>>());
    let mut p = core.settings().active().cloned().unwrap();
    p.color = ColorMode::Gray;
    core.save_profile(p).unwrap();
    let grey = core.recent_again(entry.entry.id).unwrap();
    let [r, g, b] = mark(&core, grey[0].id);
    assert!(r == g && g == b, "{r} {g} {b}");

    let order: Vec<_> = grey.iter().map(|p| (p.id, p.rotate)).collect();
    let second = core.save_pdf(&order, Some("Brief")).await.unwrap();
    assert_ne!(second.files[0], entry.entry.files[0]);
    assert_eq!(std::fs::read(&entry.entry.files[0]).unwrap(), first);
    assert_eq!(core.recent_entries().len(), 2);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_frame_drawn_by_hand_stays_and_can_be_changed() {
    let (core, h, dir) = setup("frame").await;
    change(&core, |s| s.raw_keep = true);
    let order = scan(&core, &h, &[BLUE]).await;
    let quad = [[400., 400.], [800., 400.], [800., 900.], [400., 900.]];
    let cut = core.recrop(order[0].0, Frame { angle: 0., quad }).unwrap();
    core.save_pdf(&[(cut.id, 0)], None).await.unwrap();
    let again = core.recent_again(core.recent_entries()[0].id).unwrap();
    assert_eq!((again[0].width, again[0].height), (400, 500));
    let f = core.page_frame(again[0].id).unwrap();
    assert_eq!((f.width, f.height, f.automatic), (W, H, false));
    assert_eq!(f.quad, quad);
    let whole = core.recrop(again[0].id, Frame::whole(W, H)).unwrap();
    assert_eq!((whole.width, whole.height), (W, H));
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn they_go_with_the_entry_the_button_and_the_switch() {
    let (core, h, dir) = setup("delete").await;
    change(&core, |s| s.raw_keep = true);
    let one = saved(&core, &h, &[BLUE]).await;
    let two = saved(&core, &h, &[RED]).await;
    assert_eq!(raw_folders(&dir), 2);
    assert_eq!(core.raw_scans_info().documents, 2);

    core.recent_remove(two).unwrap();
    assert_eq!(raw_folders(&dir), 1);
    // its id is not given again: never the pages of the one removed
    let three = saved(&core, &h, &[BLUE]).await;
    assert!(three > two && core.recent_again(two).is_err());
    let again = core.recent_again(three).unwrap();
    assert!(near(mark(&core, again[0].id), BLUE));

    let info = core.delete_raw_scans().unwrap();
    assert_eq!((info.documents, info.bytes, raw_folders(&dir)), (0, 0, 0));
    assert!(core.recent_again(one).is_err());
    assert!(core.settings().raw_keep, "the button is not the switch");

    saved(&core, &h, &[BLUE]).await;
    assert_eq!(raw_folders(&dir), 1);
    change(&core, |s| s.raw_keep = false);
    assert!(!dir.join(DIR).exists());
    assert!(core.recent().iter().all(|e| !e.raw && !e.missing));
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_smaller_limit_counts_at_once_and_a_document_over_it_is_only_saved() {
    let (core, h, dir) = setup("limit").await;
    change(&core, |s| s.raw_keep = true);
    saved(&core, &h, &[BLUE]).await;
    assert_eq!(raw_folders(&dir), 1);
    change(&core, |s| s.raw_limit_mb = 0);
    assert_eq!(raw_folders(&dir), 0);
    saved(&core, &h, &[BLUE]).await;
    assert_eq!(raw_folders(&dir), 0);
    assert_eq!(core.recent_entries().len(), 2);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_raw_scan_that_cannot_be_written_never_stops_the_saving() {
    let (core, h, dir) = setup("full").await;
    change(&core, |s| s.raw_keep = true);
    // a file in the folder's place: every write there fails, as on a full disk
    std::fs::write(dir.join(DIR), b"x").unwrap();
    let id = saved(&core, &h, &[BLUE]).await;
    let e = core.recent_entry(id).unwrap();
    assert!(e.files[0].is_file());
    assert!(!core.recent()[0].raw);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_damaged_one_opens_nothing() {
    let (core, h, dir) = setup("damaged").await;
    change(&core, |s| s.raw_keep = true);
    let id = saved(&core, &h, &[BLUE]).await;
    let folder = std::fs::read_dir(dir.join(DIR)).unwrap().next().unwrap();
    let page = folder.unwrap().path().join("001.jpg");
    let half = std::fs::read(&page).unwrap();
    std::fs::write(&page, &half[..half.len() / 2]).unwrap();
    assert!(core.recent_again(id).is_err());
    assert_eq!(core.held_pages(), 0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn backups_and_diagnostics_know_nothing_of_them_and_an_import_keeps_them() {
    let (core, h, dir) = setup("backup").await;
    let file = dir.join("out").join("sicherung.json");
    std::fs::create_dir_all(dir.join("out")).unwrap();
    core.export_backup(&file).unwrap();
    change(&core, |s| s.raw_keep = true);
    saved(&core, &h, &[BLUE]).await;
    // a backup made while it was off does not delete them, one made while on switches nothing on
    core.import_backup(&file, true).unwrap();
    assert!(core.settings().raw_keep);
    assert_eq!(raw_folders(&dir), 1);
    core.export_backup(&file).unwrap();
    assert!(std::fs::metadata(&file).unwrap().len() < 100_000);
    change(&core, |s| s.raw_keep = false);
    core.import_backup(&file, true).unwrap();
    assert!(!core.settings().raw_keep);
    let before = core.backup_before_update("0.0.1").unwrap();
    assert!(!before.join(DIR).exists());
    let env = Environment {
        os: "Test".into(),
        webview: None,
    };
    assert!(!core.diagnostics(&env).contains("001.jpg"));
    let _ = std::fs::remove_dir_all(&dir);
}
