//! The log says "with text recognition" only when the PDF's text was really read; without text
//! recognition on this system (no Tesseract, no Windows OCR language) it warns once instead.
//! End to end with the test scanner, in a temporary folder.

use std::path::PathBuf;
use std::sync::Arc;

use lectoscan_app::core::{AppDirs, Core};
use lectoscan_app::profiles::SaveTarget;
use lectoscan_net::Trigger;
use lectoscan_net::fake::FakeScanner;

const IDENTITY: &str = r#"{
  "host_id": "1122334455667788",
  "host_mac": "020000000001",
  "host_port": 55265,
  "json_calls": [
    {"sub": "0x0410", "request": {"current_user_id": "user-1"}},
    {"sub": "0x0610", "request": {"prof_id": "prof-1"}}
  ]
}"#;

/// A small sheet of white paper with a few dark lines (made up).
fn sheet() -> Vec<u8> {
    use image::{Rgb, RgbImage};
    let img = RgbImage::from_fn(620, 874, |x, y| {
        let print = (100..500).contains(&x) && y > 150 && y < 450 && (y / 9) % 3 == 0;
        let g = if print { 30 } else { 245 };
        Rgb([g, g, g])
    });
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 85)
        .encode_image(&img)
        .unwrap();
    out
}

fn temp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("lectoscan-ocrlog-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[tokio::test]
async fn the_log_tells_text_recognition_only_when_it_read_the_text() {
    let dir = temp("save");
    std::fs::write(dir.join("identity.json"), IDENTITY).unwrap();
    let (ep, h) = FakeScanner::start().await;
    let core = Arc::new(Core::with_endpoint(AppDirs { base: dir.clone() }, ep));
    let mut p = core.settings().active().cloned().unwrap();
    p.name_pattern = "Scan {nr}".into();
    p.ocr = true;
    p.crop = false;
    p.auto_rotate = false;
    p.drop_blank = false;
    p.set_targets(vec![SaveTarget::folder(dir.join("out"))]);
    core.save_profile(p).unwrap();
    h.images(vec![sheet()], 620, 874);
    for _ in 0..2 {
        h.pages(1);
        core.connect().await;
        let r = core.scan(Trigger::Pc).await;
        assert!(r.error.is_none(), "{:?}", r.error);
        let order: Vec<(u64, u16)> = r.pages.iter().map(|p| (p.id, 0)).collect();
        core.save_pdf(&order, None).await.unwrap();
    }
    let log = core.log().lines();
    let saved: Vec<&String> = log
        .iter()
        .filter(|l| l.contains("saved 2 pages as PDF"))
        .collect();
    assert_eq!(saved.len(), 2, "{log:#?}");
    let warnings = log
        .iter()
        .filter(|l| l.contains("text recognition is not available"))
        .count();
    if lectoscan_doc::ocr::available() {
        assert!(
            saved.iter().all(|l| l.contains("with text recognition")),
            "{log:#?}"
        );
        assert_eq!(warnings, 0, "{log:#?}");
    } else {
        // no text layer: the PDF is saved without text, and the log says why, once
        assert!(
            saved.iter().all(|l| !l.contains("text recognition")),
            "{log:#?}"
        );
        assert_eq!(warnings, 1, "{log:#?}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}
