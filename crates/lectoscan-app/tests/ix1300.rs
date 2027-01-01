//! The app with an iX1300 (the test scanner in its iX1300 mode): the setup step that checks the
//! computer ScanSnap Home registered, PC and button scans through the same page pipeline, pages
//! turned upright, and what the iX1300 does not have.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use image::{GenericImageView, Rgb, RgbImage};
use lectoscan_app::core::{AppDirs, Connection, Core, PanelSync, Poll};
use lectoscan_app::diag::Environment;
use lectoscan_net::Trigger;
use lectoscan_net::fake::{FakeHandle, FakeModel, FakeScanner};
use lectoscan_proto::model::IX1300;

fn temp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!(
        "lectoscan-ix1300-app-{}-{name}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A core without an identity (the setup makes one) and the fake iX1300.
async fn setup(name: &str) -> (Arc<Core>, FakeHandle, PathBuf) {
    let dir = temp(name);
    std::fs::write(
        dir.join("settings.json"),
        r#"{"language": "de", "crop": false, "auto_rotate": false}"#,
    )
    .unwrap();
    let (ep, h) = FakeScanner::start_as(FakeModel::Ix1300).await;
    let core = Arc::new(Core::with_endpoint(AppDirs { base: dir.clone() }, ep));
    let mut s = core.settings();
    s.folder = dir.join("out");
    core.set_settings(s).unwrap();
    (core, h, dir)
}

/// A page dark at the top and light at the bottom: the iX1300 delivers its pages upside down
/// (ix1300-wifi `PROTOCOL.md` 8.9), so upright it is light at the top.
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
async fn the_setup_says_to_use_scansnap_home_first_and_then_connects() {
    let (core, h, dir) = setup("setup").await;
    h.ix1300_host_id(None);
    let e = core.pair().await.unwrap_err();
    assert!(e.contains("ScanSnap Home einrichten"), "{e}");
    assert_eq!(core.model(), Some(&IX1300));
    assert_eq!(core.connect().await, Connection::NotPaired);
    // ScanSnap Home registered its computer: the setup goes through, nothing written
    h.ix1300_host_id(Some([0x0A; 8]));
    assert!(!core.pairing_needs_panel().await, "no touch panel");
    let done = core.pair().await.unwrap();
    assert!(done.profile_written, "ready at once");
    assert!(!h.ix1300_reserved(), "the check released the scanner");
    assert_eq!(core.connect().await, Connection::Connected);
    assert!(h.ix1300_reserved(), "the session holds the reservation");
    assert_eq!(
        core.connection_text(&Connection::Connected),
        "Verbunden mit ScanSnap iX1300"
    );
    let r = h.ix1300_reservations();
    assert_eq!(r.last().unwrap()[108..116], [0x0A; 8], "the registered ID");
    let text = core.diagnostics(&Environment {
        os: "Testsystem".into(),
        webview: None,
    });
    assert!(
        text.contains(
            "ScanSnap iX1300 (VENS, reserved with the host ID ScanSnap Home registered, tested on a real device"
        ),
        "{text}"
    );
    // no panel, no profiles there, no counters
    assert_eq!(core.sync_panel().await, PanelSync::Idle);
    assert!(core.rename_on_panel().await.is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn another_computer_holding_it_is_busy() {
    let (core, h, dir) = setup("busy").await;
    core.pair().await.unwrap();
    h.ix1300_occupied(true);
    assert_eq!(core.connect().await, Connection::Busy);
    h.ix1300_occupied(false);
    assert_eq!(core.connect().await, Connection::Connected);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn pc_and_button_scans_go_through_the_same_pipeline_upright() {
    let (core, h, dir) = setup("scan").await;
    core.pair().await.unwrap();
    assert_eq!(core.connect().await, Connection::Connected);
    h.pages(2);
    h.images(vec![upside_down_page()], 400, 200);
    let r = core.scan(Trigger::Pc).await;
    assert!(r.error.is_none(), "{:?}", r.error);
    assert_eq!(r.pages.len(), 4, "two sheets, both sides");
    let jpeg = core.page_jpeg(r.pages[0].id).unwrap();
    // the fake pads the JPEG like the scanner; the real height came from the pixel size
    let img = image::load_from_memory(&jpeg).unwrap();
    assert_eq!((img.width(), img.height()), (400, 200));
    let (top, bottom) = (mean_row(&img, 10), mean_row(&img, img.height() - 10));
    assert!(top > 200 && bottom < 80, "top {top}, bottom {bottom}");
    // the Scan button, a trigger datagram
    assert!(!core.button_pressed().await.unwrap());
    h.pages(1);
    h.button_after(Duration::from_millis(200));
    let mut seen = false;
    for _ in 0..100 {
        if core.button_pressed().await.unwrap() {
            seen = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(seen, "the press was not seen");
    let r = core.scan(Trigger::Button).await;
    assert!(r.error.is_none(), "{:?}", r.error);
    assert_eq!(r.pages.len(), 2);
    // the repeats of that press start no second scan
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(!core.button_pressed().await.unwrap());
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
    core.pair().await.unwrap();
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
