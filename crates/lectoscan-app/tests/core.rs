use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use lectoscan_app::core::{AppDirs, Connection, Core, ScanProgress, save_order};
use lectoscan_net::Trigger;
use lectoscan_net::fake::{FakeHandle, FakeScanner, page_tags};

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
    let d = std::env::temp_dir().join(format!("lectoscan-core-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A core talking to a fake scanner, with an identity and an output folder in a temp dir.
async fn setup(name: &str, with_identity: bool) -> (Arc<Core>, FakeHandle, PathBuf) {
    let dir = temp(name);
    if with_identity {
        std::fs::write(dir.join("identity.json"), IDENTITY).unwrap();
    }
    let (ep, h) = FakeScanner::start().await;
    let core = Arc::new(Core::with_endpoint(AppDirs { base: dir.clone() }, ep));
    let mut s = core.settings();
    s.folder = dir.join("out");
    core.set_settings(s).unwrap();
    (core, h, dir)
}

#[tokio::test]
async fn connect_scan_and_save_in_chosen_order_and_rotation() {
    let (core, _h, dir) = setup("save", true).await;
    assert_eq!(core.connect().await, Connection::Connected);
    let r = core.scan(Trigger::Pc).await;
    assert!(r.error.is_none(), "{:?}", r.error);
    assert_eq!(r.pages.len(), 2);
    let jpeg = core.page_jpeg(r.pages[0].id).unwrap();
    assert_eq!(&jpeg[..2], &[0xff, 0xd8]);
    assert_eq!(r.pages[0].side, "front");
    assert_eq!(r.pages[1].side, "back");
    let (front, back) = (r.pages[0].id, r.pages[1].id);
    let path = core
        .save_pdf(&[(back, 90), (front, 0)], Some("Test"))
        .await
        .unwrap()
        .path
        .unwrap();
    assert_eq!(path, dir.join("out").join("Test.pdf"));
    let pdf = std::fs::read(&path).unwrap();
    let text = String::from_utf8_lossy(&pdf);
    assert!(pdf.starts_with(b"%PDF-"));
    assert!(text.contains("/Count 2"));
    assert!(text.contains("/Rotate 90"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn saving_twice_never_overwrites() {
    let (core, _h, dir) = setup("twice", true).await;
    core.connect().await;
    let r = core.scan(Trigger::Pc).await;
    let order = [(r.pages[0].id, 0)];
    let a = core
        .save_pdf(&order, Some("Gleich"))
        .await
        .unwrap()
        .path
        .unwrap();
    let b = core
        .save_pdf(&order, Some("Gleich"))
        .await
        .unwrap()
        .path
        .unwrap();
    assert_ne!(a, b);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_second_scan_while_one_runs_is_refused() {
    let (core, h, dir) = setup("lock", true).await;
    core.connect().await;
    h.stall_on(0xE0);
    let c2 = core.clone();
    let running = tokio::spawn(async move { c2.scan(Trigger::Pc).await });
    tokio::time::sleep(Duration::from_millis(200)).await;
    let second = core.scan(Trigger::Pc).await;
    assert_eq!(second.error.as_deref(), Some("Scan läuft bereits"));
    assert!(
        core.button_pressed().await.is_ok_and(|b| !b),
        "button poll skips while scanning"
    );
    running.abort();
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn without_identity_the_app_asks_for_pairing() {
    let (core, _h, dir) = setup("noid", false).await;
    assert!(!core.has_identity());
    assert_eq!(core.connect().await, Connection::NotPaired);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn not_selected_on_the_panel_is_reported() {
    let (core, h, dir) = setup("notsel", true).await;
    h.not_selected();
    assert_eq!(core.connect().await, Connection::NotSelected);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn unwritable_folder_keeps_the_pages() {
    let (core, _h, dir) = setup("unwritable", true).await;
    core.connect().await;
    let r = core.scan(Trigger::Pc).await;
    std::fs::write(dir.join("blocker"), b"file, not a folder").unwrap();
    let mut s = core.settings();
    s.folder = dir.join("blocker").join("sub");
    core.set_settings(s.clone()).unwrap();
    let order = [(r.pages[0].id, 0)];
    assert!(core.save_pdf(&order, Some("x")).await.is_err());
    s.folder = dir.join("ok");
    core.set_settings(s).unwrap();
    assert!(
        core.save_pdf(&order, Some("x")).await.is_ok(),
        "pages still there"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn button_press_is_seen() {
    let (core, h, dir) = setup("button", true).await;
    core.connect().await;
    assert!(!core.button_pressed().await.unwrap());
    h.button_after(Duration::ZERO);
    assert!(core.button_pressed().await.unwrap());
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn jam_on_second_sheet_keeps_the_first() {
    let (core, h, dir) = setup("jam", true).await;
    core.connect().await;
    h.pages(2);
    h.jam_on_sheet(2);
    let r = core.scan(Trigger::Pc).await;
    assert_eq!(r.pages.len(), 2);
    assert!(
        r.error.as_deref().is_some_and(|e| e.contains("Papierstau")),
        "{:?}",
        r.error
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn double_feed_keeps_the_pages_before_and_says_so() {
    let (core, h, dir) = setup("double", true).await;
    core.connect().await;
    h.pages(3);
    h.double_feed_after(2);
    let r = core.scan(Trigger::Pc).await;
    assert_eq!(r.pages.len(), 2, "the first sheet, both sides");
    let e = r.error.unwrap();
    assert!(
        e.contains("Zwei Blätter") && e.contains("bleiben erhalten"),
        "{e}"
    );
    assert!(e.contains("3/80/07"), "{e}");
    // detection was asked for (the profile's default)
    assert_eq!(h.mode_block().unwrap()[4], 0xD0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn an_overlap_keeps_the_sheet_read_and_says_so() {
    // the iX1600 reads an overlapping sheet to the end and reports it in its status
    let (core, h, dir) = setup("overlap", true).await;
    core.connect().await;
    h.pages(3);
    h.overlap_after(2);
    let r = core.scan(Trigger::Pc).await;
    assert_eq!(r.pages.len(), 4, "both sheets, both sides");
    let e = r.error.unwrap();
    assert!(
        e.contains("Doppeleinzug erkannt") && e.contains("auch die des letzten Blatts"),
        "{e}"
    );
    assert!(e.contains("Fehlercode 55"), "{e}");
    assert_eq!(h.sheets_fed(), 2, "the third sheet stays in the feeder");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_scan_that_ends_before_the_paper_keeps_the_pages_and_says_so() {
    // a narrow receipt, 300 dpi: the feeder before it, and after it only when all of it is there
    let scan = |rows: u32| {
        let img = image::RgbImage::from_fn(2608, rows, |x, y| {
            let on = (150..1000).contains(&y) && (900..1845).contains(&x);
            let print = on && y % 42 < 21 && x % 27 < 12;
            image::Rgb(
                [if print {
                    60
                } else if on {
                    255
                } else {
                    240
                }; 3],
            )
        });
        let mut out = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90)
            .encode_image(&img)
            .unwrap();
        out
    };
    let (core, h, dir) = setup("cut-off", true).await;
    core.connect().await;
    h.images(vec![scan(1104)], 2608, 1104);
    h.pages(1);
    let r = core.scan(Trigger::Pc).await;
    assert!(r.error.is_none(), "complete: {:?}", r.error);
    h.images(vec![scan(800)], 2608, 800);
    h.pages(1);
    let r = core.scan(Trigger::Pc).await;
    assert_eq!(r.pages.len(), 2, "both sides stay");
    let e = r.error.unwrap();
    assert!(e.contains("Blatt 1 wurde nicht ganz gescannt"), "{e}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_profile_can_switch_double_feed_detection_off() {
    let (core, h, dir) = setup("double-off", true).await;
    core.connect().await;
    let mut s = core.settings();
    for p in &mut s.profiles {
        p.double_feed = false;
    }
    core.set_settings(s).unwrap();
    h.pages(3);
    h.double_feed_after(1);
    let r = core.scan(Trigger::Pc).await;
    assert!(r.error.is_none(), "{:?}", r.error);
    assert_eq!(h.mode_block().unwrap()[4], 0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn the_scan_shortcut_is_stored_in_one_spelling_and_checked() {
    let (core, _h, dir) = setup("hotkey", false).await;
    let mut s = core.settings();
    s.scan_hotkey = true;
    s.scan_hotkey_keys = "alt+strg+p".into();
    core.set_settings(s).unwrap();
    assert_eq!(core.settings().scan_hotkey_keys, "Ctrl+Alt+P");
    assert!(core.settings().scan_hotkey);
    // plain typing never starts a scan: refused with a message, nothing changed
    let mut s = core.settings();
    s.scan_hotkey_keys = "Shift+S".into();
    let e = core.set_settings(s).unwrap_err();
    assert!(e.contains("Shift+S"), "{e}");
    assert_eq!(core.settings().scan_hotkey_keys, "Ctrl+Alt+P");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_scan_reports_its_progress_and_keeps_the_page_order() {
    let (core, h, dir) = setup("progress", true).await;
    core.connect().await;
    h.pages(6);
    h.tag_pages();
    // each sheet takes a moment, so pages are prepared while the next ones arrive
    h.feed_delay(Duration::from_millis(20));
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let r = {
        let seen = seen.clone();
        core.scan_with(Trigger::Pc, move |p| seen.lock().unwrap().push(p))
            .await
    };
    assert!(r.error.is_none(), "{:?}", r.error);
    let tags: Vec<(u32, bool)> = r
        .pages
        .iter()
        .flat_map(|p| page_tags(&core.page_jpeg(p.id).unwrap()))
        .collect();
    let expected: Vec<(u32, bool)> = (1..=6).flat_map(|s| [(s, false), (s, true)]).collect();
    assert_eq!(tags, expected);
    let seen = seen.lock().unwrap().clone();
    assert_eq!(seen.first(), Some(&ScanProgress::Scanning), "{seen:?}");
    assert_eq!(
        seen.last(),
        Some(&ScanProgress::Preparing {
            done: 12,
            total: 12
        }),
        "{seen:?}"
    );
    let done: Vec<usize> = seen
        .iter()
        .filter_map(|p| match p {
            ScanProgress::Preparing { done, total } => {
                assert_eq!(*total, 12);
                Some(*done)
            }
            ScanProgress::Scanning | ScanProgress::Between => None,
        })
        .collect();
    assert!(done.windows(2).all(|d| d[0] < d[1]), "{seen:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_scan_that_brings_nothing_reports_no_preparation() {
    let (core, h, dir) = setup("progress-empty", true).await;
    core.connect().await;
    h.pages(0);
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let r = {
        let seen = seen.clone();
        core.scan_with(Trigger::Pc, move |p| seen.lock().unwrap().push(p))
            .await
    };
    assert!(r.pages.is_empty());
    assert!(r.error.is_some());
    assert_eq!(*seen.lock().unwrap(), [ScanProgress::Scanning]);
    let _ = std::fs::remove_dir_all(&dir);
}

fn pair_list(selected: &str) -> serde_json::Value {
    serde_json::json!({"conn_user":{"select":{"id":selected,"kind":1},"users":[
        {"app_ver":1,"host_id":"aaaaaaaaaaaaaaaa","name":"PC-A"}]},
        "profiles":[{"prof_id":"p1","prof_name":"Dokument","user_id":"ua","disp_order":1,
            "scan_info":[{"color_mode":"auto"}]}],"version":3})
}

#[tokio::test]
async fn pairing_creates_identity_and_backup_then_writes_the_profile() {
    let (core, h, dir) = setup("pair", false).await;
    h.initial_list(pair_list("aaaaaaaaaaaaaaaa"));
    let first = core.pair().await.unwrap();
    assert!(!first.profile_written, "not selected yet");
    assert!(core.has_identity());
    let id = std::fs::read_to_string(dir.join("identity.json")).unwrap();
    assert_eq!(std::fs::read_dir(dir.join("backups")).unwrap().count(), 1);
    let host: serde_json::Value = serde_json::from_str(&id).unwrap();
    h.select_host(host["host_id"].as_str().unwrap());
    let second = core.pair().await.unwrap();
    assert!(second.profile_written);
    assert_eq!(
        std::fs::read_to_string(dir.join("identity.json")).unwrap(),
        id,
        "identity kept"
    );
    assert_eq!(core.connect().await, Connection::Connected);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A scan like the iX1600's: grey feeder 2608 x 840, a white card 1004 x 650 turned 1.5 degrees
/// with a thin shadow outline and some dark print.
fn card_scan() -> Vec<u8> {
    use image::{Rgb, RgbImage};
    let (c, s) = (1.5f32.to_radians().cos(), 1.5f32.to_radians().sin());
    let img = RgbImage::from_fn(2608, 840, |x, y| {
        let (dx, dy) = (x as f32 - 1400.0, y as f32 - 420.0);
        let (u, v) = (dx * c + dy * s, -dx * s + dy * c);
        let inside = u.abs() <= 502.0 && v.abs() <= 325.0;
        let edge = inside && (502.0 - u.abs() < 2.5 || 325.0 - v.abs() < 2.5);
        let print =
            inside && u.abs() < 300.0 && v.abs() < 150.0 && ((v + 150.0) / 30.0).fract() < 0.3;
        let g = if edge {
            185
        } else if print {
            40
        } else if inside {
            250
        } else {
            238
        };
        Rgb([g, g, g])
    });
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90)
        .encode_image(&img)
        .unwrap();
    out
}

#[tokio::test]
async fn pages_are_cut_to_the_paper_unless_switched_off() {
    let (core, h, dir) = setup("crop", true).await;
    h.pages(1);
    h.images(vec![card_scan()], 2608, 840);
    core.connect().await;
    let r = core.scan(Trigger::Pc).await;
    assert!(r.error.is_none(), "{:?}", r.error);
    // the card (1004 x 650) plus about 3 mm of feeder on every side (2 x 35 px at 300 dpi)
    let p = &r.pages[0];
    assert!(
        p.width.abs_diff(1075) < 30 && p.height.abs_diff(721) < 30,
        "{p:?}"
    );
    let jpeg = core.page_jpeg(p.id).unwrap();
    let img = image::load_from_memory(&jpeg).unwrap();
    assert_eq!((img.width(), img.height()), (p.width, p.height));

    let mut s = core.settings();
    s.crop = false;
    core.set_settings(s).unwrap();
    h.pages(1);
    let r = core.scan(Trigger::Pc).await;
    assert_eq!((r.pages[0].width, r.pages[0].height), (2608, 840));
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(any(windows, target_os = "macos"))]
#[tokio::test]
async fn upside_down_pages_come_with_the_turn_that_makes_them_readable() {
    let card = image::load_from_memory(include_bytes!("visitenkarte.jpg")).unwrap();
    let mut upside_down = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut upside_down, 88)
        .encode_image(&card.rotate180())
        .unwrap();
    let (core, h, dir) = setup("orient", true).await;
    let mut s = core.settings();
    s.crop = false;
    core.set_settings(s).unwrap();
    h.pages(1);
    h.images(vec![upside_down], 1004, 650);
    core.connect().await;
    let r = core.scan(Trigger::Pc).await;
    assert_eq!(r.pages[0].rotate, 180, "{:?}", r.pages[0]);

    let mut s = core.settings();
    s.auto_rotate = false;
    core.set_settings(s).unwrap();
    h.pages(1);
    let r = core.scan(Trigger::Pc).await;
    assert_eq!(r.pages[0].rotate, 0);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The card upside down is read as turned for the PDF, and its words land in the text layer;
/// switched off, the PDF has no text.
#[cfg(any(windows, target_os = "macos"))]
#[tokio::test]
async fn saved_pdf_has_the_text_layer_unless_switched_off() {
    let card = image::load_from_memory(include_bytes!("visitenkarte.jpg")).unwrap();
    let mut upside_down = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut upside_down, 88)
        .encode_image(&card.rotate180())
        .unwrap();
    let (core, h, dir) = setup("ocr", true).await;
    let mut s = core.settings();
    s.crop = false;
    core.set_settings(s).unwrap();
    assert!(core.settings().ocr);
    h.pages(1);
    h.images(vec![upside_down], 1004, 650);
    core.connect().await;
    let r = core.scan(Trigger::Pc).await;
    let order = [(r.pages[0].id, r.pages[0].rotate)];
    assert_eq!(order[0].1, 180);
    let pdf = std::fs::read(
        core.save_pdf(&order, Some("Mit Text"))
            .await
            .unwrap()
            .path
            .unwrap(),
    )
    .unwrap();
    let text = String::from_utf8_lossy(&pdf);
    assert!(
        text.contains("/Subtype /Type0 /BaseFont /GlyphLessFont /Encoding /Identity-H"),
        "no font"
    );
    assert!(
        text.contains("q -1 0 0 -1 240.96 156 cm BT 3 Tr"),
        "no turned text layer"
    );
    // "Mustermann" in the font's codes, which the ToUnicode map gives (`<0007> <004D>`: code 7
    // is "M")
    let code = |c: char| {
        let target = format!("> <{:04X}>", u32::from(c));
        let line = text
            .lines()
            .find(|l| l.ends_with(&target))
            .unwrap_or_else(|| panic!("{c} not in the ToUnicode map"));
        line[1..5].to_owned()
    };
    let hex: String = "Mustermann".chars().map(code).collect();
    assert!(text.contains(&format!("<{hex}")), "word missing");

    let mut s = core.settings();
    s.ocr = false;
    core.set_settings(s).unwrap();
    let pdf = std::fs::read(
        core.save_pdf(&order, Some("Ohne Text"))
            .await
            .unwrap()
            .path
            .unwrap(),
    )
    .unwrap();
    let text = String::from_utf8_lossy(&pdf);
    assert!(!text.contains("/Font") && !text.contains("BT 3 Tr"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Host ID of `IDENTITY`.
const OWN_HOST: &str = "1122334455667788";

/// A list where Lectoscan is a user and `selected` is picked on the panel, with `profiles` for
/// the selected user.
fn list_with_lectoscan(selected: &str, profiles: serde_json::Value) -> serde_json::Value {
    serde_json::json!({"conn_user":{"select":{"id":selected,"kind":1},"users":[
        {"app_ver":1,"host_id":"aaaaaaaaaaaaaaaa","name":"PC-A"},
        {"app_ver":1,"host_id":OWN_HOST,"name":"Lectoscan"}]},
        "profiles":profiles,"version":3})
}

fn own_profile() -> serde_json::Value {
    serde_json::json!([{"prof_id":"prof-1","prof_name":"Lectoscan","user_id":"user-1",
        "disp_order":1,"scan_info":[{"color_mode":"color"}]}])
}

fn list_reads(h: &FakeHandle) -> usize {
    h.control_cmds()
        .iter()
        .filter(|c| **c == (0x41, Some(0x0100)))
        .count()
}

#[tokio::test]
async fn selected_lectoscan_without_profile_is_reported_and_pairing_fixes_it() {
    let (core, h, dir) = setup("noprofile", true).await;
    h.initial_list(list_with_lectoscan(OWN_HOST, serde_json::json!([])));
    assert_eq!(core.connect().await, Connection::ProfileMissing);
    let before = h.list();
    let written = core.pair().await.unwrap();
    assert!(written.profile_written);
    assert_ne!(h.list(), before, "profile written");
    assert_eq!(std::fs::read_dir(dir.join("backups")).unwrap().count(), 1);
    assert_eq!(core.connect().await, Connection::Connected);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn profile_present_or_another_user_selected_is_connected() {
    let (core, h, dir) = setup("profile-ok", true).await;
    h.initial_list(list_with_lectoscan(OWN_HOST, own_profile()));
    assert_eq!(core.connect().await, Connection::Connected);

    let (core2, h2, dir2) = setup("profile-other", true).await;
    h2.initial_list(list_with_lectoscan(
        "aaaaaaaaaaaaaaaa",
        serde_json::json!([]),
    ));
    assert_eq!(
        core2.connect().await,
        Connection::Connected,
        "the empty list belongs to another user"
    );
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&dir2);
}

#[tokio::test]
async fn profiles_are_checked_once_per_connect_not_on_every_poll() {
    let (core, h, dir) = setup("profile-once", true).await;
    h.initial_list(list_with_lectoscan(OWN_HOST, serde_json::json!([])));
    assert_eq!(core.connect().await, Connection::ProfileMissing);
    let reads = list_reads(&h);
    for _ in 0..3 {
        assert!(core.button_pressed().await.is_ok());
        assert_eq!(core.connect().await, Connection::ProfileMissing);
    }
    assert_eq!(
        list_reads(&h),
        reads,
        "no list reads while the session stays"
    );

    // a new session checks again
    h.initial_list(list_with_lectoscan(OWN_HOST, own_profile()));
    core.shutdown().await;
    assert_eq!(core.connect().await, Connection::Connected);
    assert!(list_reads(&h) > reads);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn the_profile_check_never_writes() {
    let (core, h, dir) = setup("profile-readonly", true).await;
    h.initial_list(list_with_lectoscan(OWN_HOST, serde_json::json!([])));
    let before = h.list();
    assert_eq!(core.connect().await, Connection::ProfileMissing);
    assert_eq!(h.list(), before);
    assert!(
        h.control_cmds().iter().all(|(_, s)| *s != Some(0x0110)),
        "{:?}",
        h.control_cmds()
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn busy_scanner_is_reported() {
    let (core, h, dir) = setup("busy", true).await;
    h.reject_registration();
    assert_eq!(core.connect().await, Connection::Busy);
    h.accept_registration();
    assert_eq!(core.connect().await, Connection::Connected);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn saving_into_another_folder_remembers_the_last_five() {
    let (core, _h, dir) = setup("recent", true).await;
    core.connect().await;
    let r = core.scan(Trigger::Pc).await;
    let order = [(r.pages[0].id, 0)];
    let other = dir.join("andere");
    let p = core
        .save_pdf_in(&order, Some("x"), &other)
        .await
        .unwrap()
        .path
        .unwrap();
    assert!(p.starts_with(&other), "{p:?}");
    assert_eq!(core.settings().recent_folders.first(), Some(&other));
    for i in 0..7 {
        core.save_pdf_in(&order, Some("y"), &dir.join(format!("f{i}")))
            .await
            .unwrap()
            .path
            .unwrap();
    }
    let recent = core.settings().recent_folders;
    assert_eq!(recent.len(), 5);
    assert_eq!(recent[0], dir.join("f6"));
    // saving again into a known folder moves it to the front, no duplicates
    core.save_pdf_in(&order, Some("z"), &dir.join("f4"))
        .await
        .unwrap()
        .path
        .unwrap();
    let recent = core.settings().recent_folders;
    assert_eq!(recent.len(), 5);
    assert_eq!(recent[0], dir.join("f4"));
    assert_eq!(recent.iter().filter(|f| **f == dir.join("f4")).count(), 1);
    // remembered across a restart
    let again = lectoscan_app::settings::Settings::load(&dir);
    assert_eq!(again.recent_folders, recent);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A 300 dpi A6 sheet: shaded white paper, with `text` some lines of dark print.
fn sheet(text: bool) -> Vec<u8> {
    use image::{Rgb, RgbImage};
    let img = RgbImage::from_fn(1240, 1748, |x, y| {
        let shade = 240 + ((x / 40 + y / 60) % 9) as u8;
        let print = text && (200..1000).contains(&x) && y > 300 && y < 900 && (y / 18) % 3 == 0;
        let g = if print { 30 } else { shade };
        Rgb([g, g, g])
    });
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 85)
        .encode_image(&img)
        .unwrap();
    out
}

#[tokio::test]
async fn blank_back_sides_are_flagged_and_left_out_when_saving() {
    let (core, h, dir) = setup("blank", true).await;
    h.pages(2);
    h.images(vec![sheet(true), sheet(false)], 1240, 1748);
    core.connect().await;
    let r = core.scan(Trigger::Pc).await;
    assert!(r.error.is_none(), "{:?}", r.error);
    let flags: Vec<(&str, bool)> = r.pages.iter().map(|p| (p.side, p.blank)).collect();
    assert_eq!(
        flags,
        [
            ("front", false),
            ("back", true),
            ("front", false),
            ("back", true)
        ]
    );
    let all: Vec<u64> = r.pages.iter().map(|p| p.id).collect();
    let order = save_order(&r.pages, true);
    assert_eq!(order, [(all[0], 0), (all[2], 0)]);
    assert_eq!(save_order(&r.pages, false).len(), 4);
    let pdf = std::fs::read(
        core.save_pdf(&order, Some("Ohne leere"))
            .await
            .unwrap()
            .path
            .unwrap(),
    )
    .unwrap();
    assert!(String::from_utf8_lossy(&pdf).contains("/Count 2"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn when_every_page_is_blank_all_are_kept() {
    let page = |id, blank| lectoscan_app::core::PageInfo {
        keep: None,
        id,
        sheet: 1,
        side: "front",
        width: 10,
        height: 10,
        rotate: 90,
        blank,
    };
    assert_eq!(
        save_order(&[page(1, true), page(2, true)], true),
        [(1, 90), (2, 90)]
    );
    assert_eq!(
        save_order(&[page(1, true), page(2, false)], true),
        [(2, 90)]
    );
    assert!(save_order(&[], true).is_empty());
}

#[tokio::test]
async fn grey_pages_are_converted_on_the_pc_and_saved_as_grey() {
    let (core, h, dir) = setup("grey", true).await;
    let mut s = core.settings();
    s.color = false;
    core.set_settings(s).unwrap();
    h.pages(1);
    h.images(vec![sheet(true), sheet(false)], 1240, 1748);
    core.connect().await;
    let r = core.scan(Trigger::Pc).await;
    assert!(r.error.is_none(), "{:?}", r.error);
    let jpeg = core.page_jpeg(r.pages[0].id).unwrap();
    assert_eq!(lectoscan_doc::page::jpeg_components(&jpeg), Some(1));
    let pdf = core
        .save_pdf(&[(r.pages[0].id, 0)], Some("Grau"))
        .await
        .unwrap()
        .path
        .unwrap();
    let text = String::from_utf8_lossy(&std::fs::read(pdf).unwrap()).into_owned();
    assert!(text.contains("/ColorSpace /DeviceGray"), "{text:.400}");

    // colour stays colour
    let mut s = core.settings();
    s.color = true;
    core.set_settings(s).unwrap();
    h.pages(1);
    let r = core.scan(Trigger::Pc).await;
    let jpeg = core.page_jpeg(r.pages[0].id).unwrap();
    assert_eq!(lectoscan_doc::page::jpeg_components(&jpeg), Some(3));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A 300 dpi A6 sheet like [`sheet`] with print and a red stamp of 20 x 15 mm.
fn stamped_sheet() -> Vec<u8> {
    let mut img = image::load_from_memory(&sheet(true)).unwrap().to_rgb8();
    for y in 1100..1280 {
        for x in 700..940 {
            img.put_pixel(x, y, image::Rgb([200, 40, 50]));
        }
    }
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 85)
        .encode_image(&img)
        .unwrap();
    out
}

#[tokio::test]
async fn automatic_colour_makes_each_page_colour_grey_or_black_and_white() {
    let (core, h, dir) = setup("auto-colour", true).await;
    let mut p = core.settings().active().cloned().unwrap();
    p.color = lectoscan_app::profiles::ColorMode::Auto;
    let s = core.save_profile(p).unwrap();
    assert!(s.color, "the scanner scans colour");
    h.pages(1);
    h.images(vec![sheet(true), stamped_sheet()], 1240, 1748);
    core.connect().await;
    let r = core.scan(Trigger::Pc).await;
    assert!(r.error.is_none(), "{:?}", r.error);
    assert_eq!(r.pages.len(), 2);
    // the black and white page is shown, read and saved as JPEG in grey
    let front = core.page_jpeg(r.pages[0].id).unwrap();
    assert_eq!(lectoscan_doc::page::jpeg_components(&front), Some(1));
    let back = core.page_jpeg(r.pages[1].id).unwrap();
    assert_eq!(lectoscan_doc::page::jpeg_components(&back), Some(3));
    assert!(
        core.log()
            .lines()
            .iter()
            .any(|l| l.ends_with("colour: sheet 1 front BW, sheet 1 back colour")),
        "{:?}",
        core.log().lines()
    );
    let pdf = core
        .save_pdf(&[(r.pages[0].id, 0), (r.pages[1].id, 0)], Some("Gemischt"))
        .await
        .unwrap()
        .path
        .unwrap();
    let text = String::from_utf8_lossy(&std::fs::read(pdf).unwrap()).into_owned();
    assert_eq!(
        text.matches("/Filter /CCITTFaxDecode").count(),
        1,
        "{text:.600}"
    );
    assert_eq!(text.matches("/Filter /DCTDecode").count(), 1, "{text:.600}");
    assert!(text.contains("/GTS_PDFA1"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn search_offers_only_ssnr_scanners_and_lists_the_others() {
    let (core, h, dir) = setup("search-dialects", false).await;
    assert_eq!(core.search().await, [std::net::Ipv4Addr::LOCALHOST]);
    h.answer_as(&[lectoscan_net::fake::FakeReply::V2ss]);
    assert!(core.search().await.is_empty());
    let all = core.search_all().await;
    assert_eq!(all.len(), 1, "{all:?}");
    assert!(!all[0].supported());
    assert_eq!(all[0].reply.model.as_deref(), Some("ScanSnap iX2500"));
    // the older VENS reply of an iX500 is offered since 0.1.3
    h.answer_as(&[lectoscan_net::fake::FakeReply::Ix500]);
    assert_eq!(core.search().await, [std::net::Ipv4Addr::LOCALHOST]);
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn saved_documents_are_listed_and_can_be_renamed_moved_and_removed() {
    use lectoscan_app::profiles::{Destination, Format};
    use std::sync::atomic::{AtomicUsize, Ordering};
    let (core, _h, dir) = setup("history", true).await;
    let changes = Arc::new(AtomicUsize::new(0));
    let seen = changes.clone();
    core.on_history_change(move || {
        seen.fetch_add(1, Ordering::SeqCst);
    });
    assert!(core.recent().is_empty());
    core.connect().await;
    let r = core.scan(Trigger::Pc).await;
    let order: Vec<(u64, u16)> = r.pages.iter().map(|p| (p.id, 0)).collect();
    let pdf = core
        .save_pdf(&order, Some("Brief"))
        .await
        .unwrap()
        .path
        .unwrap();
    // a profile that saves JPEGs into a folder of its own: one file per page, one entry
    let mut jpeg = core.settings().active().unwrap().clone();
    jpeg.id = String::new();
    jpeg.name = "Fotos".into();
    jpeg.format = Format::Jpeg;
    jpeg.folder = dir.join("fotos");
    let s = core.save_profile(jpeg).unwrap();
    let jpeg = s
        .profiles
        .iter()
        .find(|p| p.name == "Fotos")
        .unwrap()
        .clone();
    core.save_as(&order, Some("Urlaub"), &jpeg).await.unwrap();
    assert_eq!(changes.load(Ordering::SeqCst), 2);

    let list = core.recent();
    assert_eq!(list.len(), 2);
    let (photos, letter) = (&list[0], &list[1]);
    assert_eq!(photos.name, "Urlaub_01.jpg");
    assert_eq!(photos.entry.files.len(), 2);
    assert_eq!(photos.entry.pages, 2);
    assert_eq!(photos.entry.profile_name, "Fotos");
    assert_eq!(letter.entry.files, vec![pdf.clone()]);
    assert_eq!(letter.entry.title, "Brief");
    assert_eq!(letter.entry.destination, Destination::Folder);
    assert_eq!(letter.entry.paperless_task, None);
    assert!(letter.entry.time > 1_700_000_000);
    assert!(!letter.missing);

    // renamed on the disk and in the list
    let renamed = core
        .recent_rename(letter.entry.id, "Stromrechnung")
        .unwrap();
    assert_eq!(renamed.name, "Stromrechnung.pdf");
    assert!(!pdf.exists());
    assert!(dir.join("out").join("Stromrechnung.pdf").is_file());
    assert!(core.recent_rename(letter.entry.id, "CON").is_err());
    // moved into the JPEG profile's folder
    let moved = core.recent_move(letter.entry.id, &jpeg.id).unwrap();
    assert_eq!(
        moved.entry.files,
        vec![dir.join("fotos").join("Stromrechnung.pdf")]
    );
    assert!(moved.entry.files[0].is_file());
    assert_eq!(
        core.recent_move(letter.entry.id, "no-such-profile")
            .unwrap_err(),
        lectoscan_app::i18n::t("recent.profile_gone")
    );
    // deleted outside Lectoscan: missing, and taken off the list
    std::fs::remove_file(&moved.entry.files[0]).unwrap();
    assert!(core.recent()[1].missing);
    assert!(core.recent_rename(letter.entry.id, "Neu").is_err());
    core.recent_remove(letter.entry.id).unwrap();
    assert!(core.recent_remove(letter.entry.id).is_err());
    assert_eq!(core.recent().len(), 1);
    assert_eq!(changes.load(Ordering::SeqCst), 5);

    // kept across a restart; the diagnostics tell how many, never which
    let again = Core::new(AppDirs { base: dir.clone() });
    assert_eq!(again.recent_entries(), core.recent_entries());
    let diag = again.diagnostics(&lectoscan_app::diag::Environment {
        os: "Testsystem".into(),
        webview: None,
    });
    let line = diag.lines().find(|l| l.starts_with("Recently saved"));
    assert_eq!(
        line.map(|l| l.split_whitespace().last()),
        Some(Some("1")),
        "{diag}"
    );
    assert!(!diag.contains("Urlaub"), "{diag}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn counters_are_read_when_the_session_opens_and_after_each_scan() {
    let (core, h, dir) = setup("counters", true).await;
    h.counters(189_998, 40, 7);
    assert_eq!(core.counters(), None, "nothing read before a session");
    assert_eq!(core.connect().await, Connection::Connected);
    let c = core.counters().unwrap();
    assert_eq!((c.total, c.counter_b, c.counter_c), (189_998, 40, 7));
    assert_eq!(core.device().unwrap().product, "ScanSnap iX1600");
    let reads = |h: &FakeHandle| h.cdbs().iter().filter(|c| c[0] == 0xD9).count();
    assert_eq!(reads(&h), 1);
    // two sheets: the fake counts each one; the read comes after the job is released
    h.pages(2);
    let r = core.scan(Trigger::Pc).await;
    assert!(r.error.is_none(), "{:?}", r.error);
    assert_eq!(core.counters().unwrap().total, 190_000);
    assert_eq!(reads(&h), 2);
    let ops: Vec<u8> = h.cdbs().iter().map(|c| c[0]).collect();
    let d6 = ops.iter().rposition(|&o| o == 0xD6).unwrap();
    let d9 = ops.iter().rposition(|&o| o == 0xD9).unwrap();
    assert!(d9 > d6, "never during a scan: {ops:02x?}");
    // a scan that fed nothing reads nothing
    let r = core.scan(Trigger::Pc).await;
    assert!(r.pages.is_empty());
    assert_eq!(reads(&h), 2);
    let log = core.log().lines().join("\n");
    assert!(log.contains("counters: total 189998"), "{log}");
    assert!(log.contains("counters: total 190000"), "{log}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_failed_counter_read_keeps_the_session_and_the_last_values() {
    let (core, h, dir) = setup("counters-short", true).await;
    h.counters(500, 500, 500);
    assert_eq!(core.connect().await, Connection::Connected);
    h.counter_reply(Some(vec![0; 4]));
    let r = core.scan(Trigger::Pc).await;
    assert!(r.error.is_none(), "{:?}", r.error);
    assert_eq!(r.pages.len(), 2);
    assert_eq!(
        core.counters().unwrap().total,
        500,
        "the values read before stay"
    );
    assert!(core.log().lines().join("\n").contains("counters not read"));
    // still connected: the next scan works and reads again
    h.counter_reply(None);
    h.pages(1);
    let r = core.scan(Trigger::Pc).await;
    assert!(r.error.is_none(), "{:?}", r.error);
    assert_eq!(core.counters().unwrap().total, 502);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_roller_reminder_starts_at_190000() {
    use lectoscan_app::core::{ROLLER_DUE_SOON, ROLLER_SET_SHEETS, roller_due_soon};
    assert_eq!(ROLLER_SET_SHEETS, 200_000);
    assert_eq!(ROLLER_DUE_SOON, 190_000);
    assert!(!roller_due_soon(0));
    assert!(!roller_due_soon(189_999));
    assert!(roller_due_soon(190_000));
    assert!(roller_due_soon(250_000));
}

#[tokio::test]
async fn the_autostart_setting_follows_the_systems_entry() {
    // macOS: a login item there while settings.json says off (an entry of 0.1.3) turns it on
    let (core, _h, dir) = setup("autostart-sync", false).await;
    assert!(!core.settings().autostart);
    assert_eq!(core.sync_autostart(true), Ok(true));
    assert!(core.settings().autostart, "the checkbox shows it on");
    let saved = std::fs::read_to_string(dir.join("settings.json")).unwrap();
    assert!(saved.contains("\"autostart\": true"), "{saved}");
    assert_eq!(core.sync_autostart(true), Ok(false), "nothing to change");
    // removed in System Settings: off again
    assert_eq!(core.sync_autostart(false), Ok(true));
    assert!(!core.settings().autostart);
    let _ = std::fs::remove_dir_all(&dir);
}
