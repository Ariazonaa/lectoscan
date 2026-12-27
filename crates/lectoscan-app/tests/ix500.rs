//! The app with an iX500 (the test scanner in its iX500 mode, the older `VENS` dialect):
//! pairing with the factory Wi-Fi password, asking for a changed one, keeping it in the
//! credential store, PC and button scans through the page pipeline, what has no meaning there.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use image::{Rgb, RgbImage};
use lectoscan_app::core::{AppDirs, Connection, Core, PanelSync, Poll};
use lectoscan_app::diag::Environment;
use lectoscan_app::secrets::{Kind, MemoryStore, SCANNER, SecretStore};
use lectoscan_net::Trigger;
use lectoscan_net::fake::{FakeHandle, FakeModel, FakeScanner};
use lectoscan_proto::ix500::ReserveMode;
use lectoscan_proto::model::IX500;

const IDENTITY: &str = r#"{
  "host_id": "1122334455667788",
  "host_mac": "020000000001",
  "host_port": 0,
  "json_calls": [
    {"sub": "0x0410", "request": {"current_user_id": "aaaabbbbccccddddeeeeffff00001111"}},
    {"sub": "0x0610", "request": {"prof_id": "99998888777766665555444433332222"}}
  ]
}"#;

fn temp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("lectoscan-ix500-app-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

async fn setup(name: &str) -> (Arc<Core>, FakeHandle, PathBuf, Arc<MemoryStore>) {
    let dir = temp(name);
    std::fs::write(dir.join("identity.json"), IDENTITY).unwrap();
    std::fs::write(
        dir.join("settings.json"),
        r#"{"language": "de", "crop": false, "auto_rotate": false}"#,
    )
    .unwrap();
    let (ep, h) = FakeScanner::start_as(FakeModel::Ix500).await;
    let store = Arc::new(MemoryStore::default());
    let core = Arc::new(
        Core::with_endpoint(AppDirs { base: dir.clone() }, ep).with_secret_store(store.clone()),
    );
    let mut s = core.settings();
    s.folder = dir.join("out");
    core.set_settings(s).unwrap();
    (core, h, dir, store)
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
async fn pairing_registers_with_the_factory_password() {
    let (core, h, dir, _store) = setup("pair").await;
    let done = core.pair().await.unwrap();
    assert!(done.profile_written, "no panel: it can scan at once");
    assert_eq!(core.model(), Some(&IX500));
    assert!(!core.scanner_password_wanted());
    assert!(
        dir.join("ix500.json").exists(),
        "the host ID that worked is kept"
    );
    assert_eq!(core.connect().await, Connection::Connected);
    assert_eq!(
        core.connection_text(&Connection::Connected),
        "Verbunden mit ScanSnap iX500"
    );
    let r = h.ix500_registered().unwrap();
    assert_eq!(
        (r.mode, r.password.as_deref()),
        (ReserveMode::Pc, Some("0005"))
    );
    let text = core.diagnostics(&Environment {
        os: "Testsystem".into(),
        webview: None,
    });
    assert!(
        text.contains("ScanSnap iX500 (VENS, older layout: registration with the Wi-Fi password"),
        "{text}"
    );
    assert!(
        text.contains("tested on a real device") && !text.contains("support new"),
        "{text}"
    );
    // the log says how it registered, without the password, host ID or serial number
    assert!(text.contains("registered as ScanSnap Home does"), "{text}");
    assert!(!text.contains("0a11223344550000"), "{text}");
    // no panel: nothing to write there, nothing to rename
    assert_eq!(core.sync_panel().await, PanelSync::Idle);
    let e = core.rename_on_panel().await.unwrap_err();
    assert!(e.contains("noch nicht möglich"), "{e}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_changed_password_is_asked_for_and_kept_in_the_credential_store() {
    let (core, h, dir, store) = setup("password").await;
    h.ix500_password(Some("Secret12"));
    assert_eq!(core.connect().await, Connection::NotPaired);
    assert!(core.scanner_password_wanted(), "the setup asks for it");
    let e = core.pair().await.unwrap_err();
    assert!(e.contains("Werks-Passwort"), "{e}");
    assert!(
        core.set_scanner_password("so long ago").is_err(),
        "no spaces"
    );
    core.set_scanner_password("wrong").unwrap();
    let e = core.pair().await.unwrap_err();
    assert!(e.contains("eingegebene"), "{e}");
    core.set_scanner_password("Secret12").unwrap();
    assert!(!core.scanner_password_wanted());
    assert!(core.pair().await.unwrap().profile_written);
    assert_eq!(
        store
            .get(Kind::ScannerPassword, SCANNER)
            .unwrap()
            .as_deref(),
        Some("Secret12")
    );
    assert_eq!(core.connect().await, Connection::Connected);
    assert_eq!(
        h.ix500_registered().unwrap().password.as_deref(),
        Some("Secret12")
    );
    // the password never reaches the diagnostics
    let text = core.diagnostics(&Environment {
        os: "Testsystem".into(),
        webview: None,
    });
    assert!(!text.contains("Secret12"), "{text}");
    // empty: back to the factory password
    core.set_scanner_password("").unwrap();
    assert_eq!(store.get(Kind::ScannerPassword, SCANNER).unwrap(), None);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_scanner_that_knows_no_host_of_ours_explains_the_usb_set_up() {
    let (core, h, dir, _store) = setup("usb").await;
    h.ix500_announce_setup(false);
    h.ix500_connect_ok(false);
    let e = core.pair().await.unwrap_err();
    assert!(e.contains("USB"), "{e}");
    match core.connect().await {
        Connection::Failed(m) => assert!(m.contains("ScanSnap Home"), "{m}"),
        other => panic!("{other:?}"),
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn pc_and_button_scans_go_through_the_pipeline() {
    let (core, h, dir, _store) = setup("scan").await;
    core.pair().await.unwrap();
    core.connect().await;
    h.pages(2);
    h.images(vec![page()], 400, 560);
    let r = core.scan(Trigger::Pc).await;
    assert!(r.error.is_none(), "{:?}", r.error);
    assert_eq!(r.pages.len(), 4, "two sheets, both sides");
    let jpeg = core.page_jpeg(r.pages[0].id).unwrap();
    assert!(image::load_from_memory(&jpeg).is_ok());
    // the Scan button, a UDP notice from the scanner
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
async fn the_model_is_remembered_and_names_the_setup_text() {
    let (core, _h, dir, store) = setup("remember").await;
    assert_eq!(core.model(), None);
    assert_eq!(core.setup_kind().await, "vens_old", "found by the search");
    assert_eq!(core.connect().await, Connection::Connected);
    assert!(dir.join("model.json").exists());
    // the next start knows it before the scanner answers
    let (ep, _h2) = FakeScanner::start_as(FakeModel::Ix500).await;
    let again = Core::with_endpoint(AppDirs { base: dir.clone() }, ep).with_secret_store(store);
    assert_eq!(again.model(), Some(&IX500));
    assert_eq!(again.setup_kind().await, "vens_old");
    assert_eq!(again.connect().await, Connection::Connected);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn the_setup_text_follows_the_kind_of_scanner() {
    for (model, kind) in [
        (FakeModel::Ix1600, "panel"),
        (FakeModel::Ix1300, "vens_new"),
        (FakeModel::Ix100, "vens_old"),
    ] {
        let dir = temp(&format!("kind-{kind}"));
        std::fs::write(dir.join("identity.json"), IDENTITY).unwrap();
        let (ep, _h) = FakeScanner::start_as(model).await;
        let core = Core::with_endpoint(AppDirs { base: dir.clone() }, ep)
            .with_secret_store(Arc::new(MemoryStore::default()));
        assert_eq!(core.setup_kind().await, kind, "{model:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }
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
    let (core, h, dir, _store) = setup("early").await;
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
