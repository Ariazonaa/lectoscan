//! The app with an iX1500 (the fake scanner in its iX1500 mode): the model is named, the Scan
//! button arrives by UDP, pages come upside down and are turned, no page counters are asked for.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use image::{GenericImageView, Rgb, RgbImage};
use lectoscan_app::core::{AppDirs, Connection, Core, Poll};
use lectoscan_app::diag::Environment;
use lectoscan_app::profiles::Format;
use lectoscan_net::Trigger;
use lectoscan_net::fake::{FakeHandle, FakeModel, FakeScanner};
use lectoscan_proto::model::IX1500;

/// Host port 0: the button listener takes a free port, so the tests can run side by side.
const IDENTITY: &str = r#"{
  "host_id": "1122334455667788",
  "host_mac": "020000000001",
  "host_port": 0,
  "json_calls": [
    {"sub": "0x0410", "request": {"current_user_id": "user-1"}},
    {"sub": "0x0610", "request": {"prof_id": "prof-1"}}
  ]
}"#;

fn temp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("lectoscan-ix1500-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

async fn setup(name: &str) -> (Arc<Core>, FakeHandle, PathBuf) {
    let dir = temp(name);
    std::fs::write(dir.join("identity.json"), IDENTITY).unwrap();
    std::fs::write(
        dir.join("settings.json"),
        r#"{"language": "de", "crop": false, "auto_rotate": false}"#,
    )
    .unwrap();
    let (ep, h) = FakeScanner::start_as(FakeModel::Ix1500).await;
    let core = Arc::new(Core::with_endpoint(AppDirs { base: dir.clone() }, ep));
    let mut s = core.settings();
    s.folder = dir.join("out");
    core.set_settings(s).unwrap();
    (core, h, dir)
}

#[tokio::test]
async fn the_model_is_named_in_the_status_and_the_diagnostics() {
    let (core, h, dir) = setup("named").await;
    assert_eq!(core.connect().await, Connection::Connected);
    assert_eq!(core.model(), Some(&IX1500));
    assert_eq!(
        core.connection_text(&Connection::Connected),
        "Verbunden mit ScanSnap iX1500"
    );
    let text = core.diagnostics(&Environment {
        os: "Testsystem".into(),
        webview: None,
    });
    assert!(
        text.contains("ScanSnap iX1500 (ssNR, support new, not tested on a real device yet)"),
        "{text}"
    );
    assert!(
        text.contains("listening for the scanner's notices"),
        "{text}"
    );
    // the iX1500 is not asked for page counters
    assert!(h.cdbs().iter().all(|c| c[0] != 0xD9));
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn the_scan_button_arrives_by_udp_and_scans() {
    let (core, h, dir) = setup("button").await;
    core.connect().await;
    assert!(!core.button_pressed().await.unwrap());
    h.button_after(Duration::ZERO);
    let mut seen = false;
    for _ in 0..100 {
        if core.button_pressed().await.unwrap() {
            seen = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(seen, "the press was not seen");
    let r = core.scan(Trigger::Button).await;
    assert!(r.error.is_none(), "{:?}", r.error);
    assert_eq!(r.pages.len(), 2);
    // the repeats of that press do not start another scan
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(!core.button_pressed().await.unwrap());
    let _ = std::fs::remove_dir_all(&dir);
}

/// Whether the PDF `bytes` names `scanner` as what it was made with.
fn made_with(bytes: &[u8], scanner: &str) -> bool {
    String::from_utf8_lossy(bytes).contains(&format!(" ({scanner}, "))
}

#[tokio::test]
async fn the_pdf_names_the_scanner_it_came_from() {
    let (core, h, dir) = setup("pdf").await;
    h.pages(1);
    h.images(vec![upside_down_page()], 400, 200);
    let core = Arc::into_inner(core).unwrap().with_raw_scans();
    let mut s = core.settings();
    s.raw_keep = true;
    core.set_settings(s).unwrap();
    core.connect().await;
    let r = core.scan(Trigger::Pc).await;
    assert!(r.error.is_none(), "{:?}", r.error);
    let order: Vec<(u64, u16)> = r.pages.iter().map(|p| (p.id, p.rotate)).collect();
    let pdf = core
        .render(&order, Format::Pdf, false)
        .await
        .unwrap()
        .remove(0);
    assert!(made_with(&pdf, "ScanSnap iX1500"));
    assert!(!String::from_utf8_lossy(&pdf).contains("iX1600"));
    let saved = core.save_pdf(&order, None).await.unwrap().path.unwrap();
    assert!(made_with(&std::fs::read(saved).unwrap(), "ScanSnap iX1500"));
    // worked on again from the raw scans, with another scanner known by then
    let id = core.recent_entries()[0].id;
    drop(core);
    std::fs::write(dir.join("model.json"), r#"{"model": "iX2500"}"#).unwrap();
    let core = Core::new(AppDirs { base: dir.clone() }).with_raw_scans();
    assert_eq!(core.model().unwrap().short, "iX2500");
    let again = core.recent_again(id).unwrap();
    let order: Vec<(u64, u16)> = again.iter().map(|p| (p.id, p.rotate)).collect();
    let pdf = core.render(&order, Format::Pdf, false).await.unwrap();
    assert!(made_with(&pdf[0], "ScanSnap iX1500"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A page dark at the top and light at the bottom, as the scanner would send a page that is
/// light at the top: the iX1500 delivers its pages upside down.
fn upside_down_page() -> Vec<u8> {
    let img = RgbImage::from_fn(400, 200, |_, y| {
        if y < 100 {
            Rgb([30, 30, 30])
        } else {
            Rgb([245, 245, 245])
        }
    });
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90)
        .encode_image(&img)
        .unwrap();
    out
}

fn mean_row(img: &image::DynamicImage, y: u32) -> u32 {
    let w = img.width();
    (0..w)
        .map(|x| u32::from(img.get_pixel(x, y).0[0]))
        .sum::<u32>()
        / w
}

#[tokio::test]
async fn pages_are_turned_upright() {
    let (core, h, dir) = setup("turned").await;
    h.pages(1);
    h.images(vec![upside_down_page()], 400, 200);
    core.connect().await;
    let r = core.scan(Trigger::Pc).await;
    assert!(r.error.is_none(), "{:?}", r.error);
    let jpeg = core.page_jpeg(r.pages[0].id).unwrap();
    let img = image::load_from_memory(&jpeg).unwrap();
    let (top, bottom) = (mean_row(&img, 10), mean_row(&img, img.height() - 10));
    assert!(top > 200 && bottom < 80, "top {top}, bottom {bottom}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Starts a scan of two sheets and presses the Scan button once the last one is fed.
async fn scan_and_press(core: &Arc<Core>, h: &FakeHandle) {
    h.feed_delay(Duration::from_millis(300));
    h.pages(2);
    let before = h.sheets_fed();
    let c = core.clone();
    let scan = tokio::spawn(async move { c.scan(Trigger::Pc).await });
    while h.sheets_fed() < before + 2 {
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    h.button_after(Duration::ZERO);
    let r = scan.await.unwrap();
    assert_eq!((r.pages.len(), r.error), (4, None));
    // the repeats of the press
    tokio::time::sleep(Duration::from_millis(200)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_press_while_the_last_pages_arrive_scans_the_next_stack() {
    let (core, h, dir) = setup("early").await;
    core.connect().await;
    scan_and_press(&core, &h).await;
    h.pages(1);
    assert_eq!(core.poll().await, Ok(Poll::Button));
    assert_eq!(core.scan(Trigger::Button).await.pages.len(), 2);
    assert_eq!(core.poll().await, Ok(Poll::Idle), "once");

    // without more paper it was impatience: no scan that finds the feeder empty
    scan_and_press(&core, &h).await;
    assert_eq!(core.poll().await, Ok(Poll::Idle));
    h.pages(1);
    assert_eq!(core.poll().await, Ok(Poll::Idle));
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn after_scansnap_home_wrote_the_list_it_is_set_up_and_scans() {
    let (core, h, dir) = setup("no-users").await;
    h.initial_list(serde_json::json!({"profiles": [
        {"prof_id": "a1", "prof_name": "ScanSnap Home", "user_id": "ssh", "disp_order": 1,
         "scan_info": [{"color_mode": "auto"}]},
        {"prof_id": "a2", "prof_name": "Folder", "user_id": "ssh", "disp_order": 2,
         "scan_info": [{"color_mode": "gray"}]}
    ], "version": 1}));
    let done = core.pair().await.unwrap();
    assert!(done.profile_written, "nothing to choose on the panel");
    assert_eq!(core.connect().await, Connection::Connected);
    h.pages(1);
    let r = core.scan(Trigger::Pc).await;
    assert_eq!((r.error, r.pages.len()), (None, 2));
    let names: Vec<String> = h.list()["profiles"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["prof_name"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(names[..2], ["ScanSnap Home", "Folder"], "still there");
    let _ = std::fs::remove_dir_all(&dir);
}
