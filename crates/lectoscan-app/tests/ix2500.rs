//! The app with an iX2500 (the test scanner in its iX2500 mode): pairing with the approval on the
//! touch panel, the pinned key, PC and button scans through the same page pipeline, and what is
//! not supported there yet.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use image::{Rgb, RgbImage};
use lectoscan_app::core::{AppDirs, Connection, Core, PanelSync};
use lectoscan_app::diag::Environment;
use lectoscan_net::Trigger;
use lectoscan_net::fake::{FakeApproval, FakeHandle, FakeModel, FakeScanner};
use lectoscan_proto::model::IX2500;

const IDENTITY: &str = r#"{
  "host_id": "1122334455667788",
  "host_mac": "020000000001",
  "host_port": 55265,
  "json_calls": [
    {"sub": "0x0410", "request": {"current_user_id": "aaaabbbbccccddddeeeeffff00001111"}},
    {"sub": "0x0610", "request": {"prof_id": "99998888777766665555444433332222"}}
  ]
}"#;

fn temp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!(
        "lectoscan-ix2500-app-{}-{name}",
        std::process::id()
    ));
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
    let (ep, h) = FakeScanner::start_as(FakeModel::Ix2500).await;
    h.ix2500_approval(FakeApproval::After(1));
    let core = Arc::new(Core::with_endpoint(AppDirs { base: dir.clone() }, ep));
    let mut s = core.settings();
    s.folder = dir.join("out");
    core.set_settings(s).unwrap();
    (core, h, dir)
}

fn page() -> Vec<u8> {
    let img = RgbImage::from_fn(400, 560, |x, y| {
        if (40..360).contains(&x) && y % 40 < 6 && y > 40 {
            Rgb([20, 20, 20])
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

#[tokio::test]
async fn pairing_asks_the_panel_and_then_the_scanner_is_connected() {
    let (core, h, dir) = setup("pair").await;
    // an identity of an earlier pairing, but no approval of this iX2500
    assert_eq!(core.connect().await, Connection::NotPaired);
    assert_eq!(core.model(), Some(&IX2500));
    assert!(core.pairing_needs_panel().await);
    let done = core.pair().await.unwrap();
    assert!(done.profile_written, "no other computer selected: ready");
    assert!(core.has_pinned_key());
    assert!(dir.join("ix2500.json").exists());
    assert_eq!(core.connect().await, Connection::Connected);
    assert_eq!(
        core.connection_text(&Connection::Connected),
        "Verbunden mit ScanSnap iX2500"
    );
    let text = core.diagnostics(&Environment {
        os: "Testsystem".into(),
        webview: None,
    });
    assert!(
        text.contains("ScanSnap iX2500 (ssNR search, HTTPS API with a pinned key, tested on"),
        "{text}"
    );
    // the approved key never reaches the diagnostics
    assert!(!text.contains("FAKEKEY"), "{text}");
    // the panel's profiles and the rename are not done on the iX2500
    assert_eq!(core.sync_panel().await, PanelSync::Idle);
    let e = core.rename_on_panel().await.unwrap_err();
    assert!(e.contains("noch nicht möglich"), "{e}");
    assert!(
        h.ix2500_profiles("AAAABBBBCCCCDDDDEEEEFFFF00001111")
            .is_some()
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_scanner_that_names_no_model_is_still_an_ix2500() {
    let (core, h, dir) = setup("names").await;
    let serial = "iX2500-TEST000002";
    h.ix2500_names(serde_json::json!({"parsed": {
        "firm_version": {"main": "0Y00"}, "system": {"scanner_name": serial}}}));
    core.pair().await.unwrap();
    assert_eq!(core.connect().await, Connection::Connected);
    let d = core.device().expect("the firmware is known");
    assert_eq!(
        (d.product.as_str(), d.revision.as_str()),
        ("ScanSnap iX2500", "0Y00")
    );

    // no firmware either: the log names the fields that came, never what is in them
    let _ = std::fs::remove_dir_all(&dir);
    let (core, h, dir) = setup("fields").await;
    h.ix2500_names(serde_json::json!({"parsed": {
        "firm_version": {"odd": "12"}, "system": {"scanner_name": serial}}}));
    core.pair().await.unwrap();
    assert_eq!(core.connect().await, Connection::Connected);
    let text = core.diagnostics(&Environment {
        os: "Testsystem".into(),
        webview: None,
    });
    assert!(text.contains("parsed.firm_version.odd"), "{text}");
    assert!(!text.contains("TEST000002"), "{text}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn pc_and_button_scans_go_through_the_same_pipeline() {
    let (core, h, dir) = setup("scan").await;
    core.pair().await.unwrap();
    core.connect().await;
    h.pages(2);
    h.images(vec![page()], 400, 560);
    let r = core.scan(Trigger::Pc).await;
    assert!(r.error.is_none(), "{:?}", r.error);
    assert_eq!(r.pages.len(), 4, "two sheets, both sides");
    let jpeg = core.page_jpeg(r.pages[0].id).unwrap();
    assert!(image::load_from_memory(&jpeg).is_ok());
    // the Scan button, read from the hardware status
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
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_changed_certificate_is_refused_until_forgotten() {
    let (core, h, dir) = setup("pin").await;
    core.pair().await.unwrap();
    h.ix2500_certificate(1);
    match core.connect().await {
        Connection::Failed(m) => assert!(m.contains("Zertifikat"), "{m}"),
        other => panic!("{other:?}"),
    }
    let e = core.pair().await.unwrap_err();
    assert!(e.contains("Zertifikat"), "{e}");
    assert!(core.has_pinned_key());
    core.forget_pinned_key().await.unwrap();
    assert!(!core.has_pinned_key());
    assert!(core.pair().await.unwrap().profile_written);
    assert_eq!(core.connect().await, Connection::Connected);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn another_computer_on_the_panel_and_a_denied_approval() {
    let (core, h, dir) = setup("selected").await;
    h.ix2500_select(Some("0123456789ABCDEF0123456789ABCDEF"));
    let done = core.pair().await.unwrap();
    assert!(
        !done.profile_written,
        "the setup waits for the choice on the panel"
    );
    assert_eq!(core.connect().await, Connection::NotSelected);
    h.ix2500_select(Some("AAAABBBBCCCCDDDDEEEEFFFF00001111"));
    assert_eq!(core.connect().await, Connection::Connected);
    core.forget_pinned_key().await.unwrap();
    h.ix2500_approval(FakeApproval::Deny);
    let e = core.pair().await.unwrap_err();
    assert!(e.contains("abgelehnt"), "{e}");
    let _ = std::fs::remove_dir_all(&dir);
}
