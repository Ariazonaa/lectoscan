//! Receipts into the receipts list and business cards into vCards, end to end: the made-up test
//! pages (the test page generator's till receipt and business card) come through the test
//! scanner, are cut, turned and read like real scans, and saving with a profile that asks for it
//! writes the list's line or the contact next to the file. Windows and macOS only, like the other
//! tests that need text recognition here (their own text recognition is always there).
#![cfg(any(windows, target_os = "macos"))]

use std::path::PathBuf;
use std::sync::Arc;

use lectoscan_app::core::{AppDirs, Core};
use lectoscan_app::profiles::{Format, Profile};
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

async fn setup(name: &str, pattern: &str) -> (Arc<Core>, FakeHandle, PathBuf) {
    let dir = std::env::temp_dir().join(format!("lectoscan-extract-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("identity.json"), IDENTITY).unwrap();
    let (ep, h) = FakeScanner::start().await;
    let core = Arc::new(Core::with_endpoint(AppDirs { base: dir.clone() }, ep));
    let mut s = core.settings();
    s.folder = dir.join("out");
    // the test pages are drawn at 150 dpi
    s.dpi = 150;
    s.name_pattern = pattern.into();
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
    let r = core.scan(Trigger::Pc).await;
    assert!(r.error.is_none(), "{:?}", r.error);
    r.pages.iter().map(|p| p.id).collect()
}

/// The active profile with `f` applied.
fn profile(core: &Core, f: impl FnOnce(&mut Profile)) -> Profile {
    let mut p = core.settings().active().cloned().unwrap();
    f(&mut p);
    p
}

#[tokio::test]
async fn a_receipt_is_named_after_its_shop_and_total_and_goes_into_the_list() {
    let pages = pages();
    let (core, h, dir) = setup("receipt", "{haendler} {betrag}").await;
    let ids = scan_sheet(&core, &h, &pages[4], &pages[5]).await;
    let name = core.suggested_name(&ids);
    assert_eq!(name, "Bäckerei Musterkorn 18,50");
    // without a text layer in the PDF: the receipt is read for the list all the same
    let p = profile(&core, |p| {
        p.receipt_csv = true;
        p.ocr = false;
    });
    let saved = core.save_as(&[(ids[0], 0)], None, &p).await.unwrap();
    let out = dir.join("out");
    assert_eq!(saved.path, Some(out.join(format!("{name}.pdf"))));
    let note = saved.note().unwrap();
    assert!(note.contains("belege.csv"), "{note}");
    let bytes = std::fs::read(out.join("belege.csv")).unwrap();
    assert!(bytes.starts_with(&[0xEF, 0xBB, 0xBF]));
    let text = String::from_utf8(bytes[3..].to_vec()).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    eprintln!("{text}");
    assert_eq!(lines.len(), 2);
    assert!(lines[0].starts_with("Datei;Datum;Uhrzeit;Händler;Betrag;Währung;Zahlungsart;"));
    assert_eq!(
        lines[1],
        "Bäckerei Musterkorn 18,50.pdf;2026-12-12;08:42;Bäckerei Musterkorn;18,50;EUR;EC;0,82;0,96;11,68;5,04;;;;"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_business_card_becomes_a_vcard_next_to_its_jpegs() {
    let pages = pages();
    let (core, h, dir) = setup("card", "Karte {nr}").await;
    let ids = scan_sheet(&core, &h, &pages[6], &pages[7]).await;
    let p = profile(&core, |p| {
        p.card_vcard = true;
        p.format = Format::Jpeg;
    });
    let order: Vec<(u64, u16)> = ids.iter().map(|id| (*id, 0)).collect();
    let saved = core.save_as(&order, None, &p).await.unwrap();
    let out = dir.join("out");
    assert_eq!(saved.path, Some(out.join("Karte 1.jpg")));
    let vcf = std::fs::read_to_string(out.join("Karte 1.vcf")).unwrap();
    eprintln!("{vcf}");
    assert!(vcf.starts_with("BEGIN:VCARD\r\nVERSION:3.0\r\n"));
    assert!(vcf.contains("N:Beispiel;Lena;;;\r\n"), "{vcf}");
    assert!(vcf.contains("FN:Lena Beispiel\r\n"));
    assert!(vcf.contains("TITLE:Projektleitung Gebäudetechnik\r\n"));
    assert!(vcf.contains("EMAIL;TYPE=INTERNET:lena.beispiel@musterwerke.example\r\n"));
    assert!(vcf.contains("TEL;TYPE=WORK,VOICE:0123 456789-21\r\n"));
    assert!(vcf.contains("ADR;TYPE=WORK:;;Beispielstraße 12;Musterstadt;;12345;\r\n"));
    assert!(vcf.contains("ORG:Musterwerke"), "{vcf}");
    let note = saved.note().unwrap();
    assert!(note.contains("Karte 1.vcf"), "{note}");
    // renamed under "Recently saved": the contact goes along
    let id = core.recent()[0].entry.id;
    core.recent_rename(id, "Lena").unwrap();
    assert!(!out.join("Karte 1.vcf").exists());
    assert_eq!(
        std::fs::read_to_string(out.join("Lena_01.vcf")).unwrap(),
        vcf
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn the_line_and_the_contact_come_with_a_document_that_arrives_later() {
    let pages = pages();
    let (core, h, dir) = setup("later", "{haendler} {betrag}").await;
    let core = Arc::into_inner(core).unwrap().with_outbox(false);
    let out = dir.join("out");
    // the NAS is away
    std::fs::write(&out, b"away").unwrap();
    let ids = scan_sheet(&core, &h, &pages[4], &pages[5]).await;
    let p = profile(&core, |p| p.receipt_csv = true);
    let saved = core.save_as(&[(ids[0], 0)], None, &p).await.unwrap();
    assert!(saved.nowhere && saved.extract_notes.is_empty());
    let ids = scan_sheet(&core, &h, &pages[6], &pages[7]).await;
    let p = profile(&core, |p| p.card_vcard = true);
    let order: Vec<(u64, u16)> = ids.iter().map(|id| (*id, 0)).collect();
    core.save_as(&order, Some("Karte"), &p).await.unwrap();
    std::fs::remove_file(&out).unwrap();
    for u in core.unsent() {
        core.unsent_now(&u.id);
    }
    core.unsent_round().await;
    let list = std::fs::read_to_string(out.join("belege.csv")).unwrap();
    let line = list.lines().nth(1).unwrap();
    assert!(
        line.starts_with(
            "Bäckerei Musterkorn 18,50.pdf;2026-12-12;08:42;Bäckerei Musterkorn;18,50;EUR;EC;"
        ),
        "{line}"
    );
    let vcf = std::fs::read_to_string(out.join("Karte.vcf")).unwrap();
    assert!(vcf.contains("FN:Lena Beispiel\r\n"), "{vcf}");
    // both follow when the document is renamed later
    let id = core.recent()[0].entry.id;
    core.recent_rename(id, "Lena").unwrap();
    assert!(out.join("Lena.vcf").exists() && !out.join("Karte.vcf").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn each_receipt_of_a_split_stack_gets_its_own_name_and_line() {
    let pages = pages();
    let (core, h, dir) = setup("split", "{haendler} {betrag}").await;
    let p = profile(&core, |p| {
        p.receipt_csv = true;
        p.ocr = false;
        p.split = lectoscan_app::profiles::Split::Sheet;
    });
    core.save_profile(p.clone()).unwrap();
    // two receipts in one go
    h.pages(2);
    h.images(
        vec![
            pages[4].0.clone(),
            pages[5].0.clone(),
            pages[4].0.clone(),
            pages[5].0.clone(),
        ],
        pages[4].1,
        pages[4].2,
    );
    core.connect().await;
    let r = core.scan(Trigger::Pc).await;
    assert!(r.error.is_none(), "{:?}", r.error);
    let order = lectoscan_app::core::save_order(&r.pages, true);
    assert_eq!(order.len(), 2);
    let p = core.bound_profile(&r.profile).0;
    let saved = core.save_parts_as(&order, None, &p).await.unwrap();
    assert!(saved.error.is_none());
    let out = dir.join("out");
    let paths: Vec<_> = saved
        .parts
        .iter()
        .map(|s| s.path.clone().unwrap())
        .collect();
    assert_eq!(
        paths,
        [
            out.join("Bäckerei Musterkorn 18,50.pdf"),
            out.join("Bäckerei Musterkorn 18,50-2.pdf")
        ]
    );
    for s in &saved.parts {
        assert!(s.note().unwrap().contains("belege.csv"));
    }
    let text = std::fs::read_to_string(out.join("belege.csv")).unwrap();
    eprintln!("{text}");
    assert_eq!(text.lines().count(), 3, "header and one line per receipt");
    assert!(text.contains("Bäckerei Musterkorn 18,50-2.pdf;2026-12-12;"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// The numbers of a name pattern are used again once a document has another name: a new receipt
/// must never take the line of the renamed one, not even when the list could not follow then.
#[tokio::test]
async fn a_new_receipt_never_takes_the_line_of_a_renamed_one() {
    let pages = pages();
    let (core, h, dir) = setup("again", "Scan {nr}").await;
    let ids = scan_sheet(&core, &h, &pages[4], &pages[5]).await;
    let p = profile(&core, |p| {
        p.receipt_csv = true;
        p.ocr = false;
    });
    let list = dir.join("out").join("belege.csv");
    let files = || -> Vec<String> {
        std::fs::read_to_string(&list)
            .unwrap()
            .lines()
            .skip(1)
            .map(|l| l.split(';').next().unwrap().to_owned())
            .collect()
    };
    let read_only = |on: bool| {
        let mut perm = std::fs::metadata(&list).unwrap().permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        perm.set_readonly(on);
        std::fs::set_permissions(&list, perm).unwrap();
    };
    core.save_as(&[(ids[0], 0)], None, &p).await.unwrap();
    core.recent_rename(core.recent()[0].entry.id, "Brot")
        .unwrap();
    assert_eq!(files(), ["Brot.pdf"]);
    core.save_as(&[(ids[0], 0)], None, &p).await.unwrap();
    assert_eq!(files(), ["Brot.pdf", "Scan 1.pdf"]);
    // the list could not follow: the next receipt catches up first
    read_only(true);
    core.recent_rename(core.recent()[0].entry.id, "Milch")
        .unwrap();
    assert_eq!(files(), ["Brot.pdf", "Scan 1.pdf"]);
    // still not writable: the new receipt is not entered over the old line, and says so
    let saved = core.save_as(&[(ids[0], 0)], None, &p).await.unwrap();
    assert!(saved.path.unwrap().is_file());
    assert_eq!(files(), ["Brot.pdf", "Scan 1.pdf"]);
    read_only(false);
    core.save_as(&[(ids[0], 0)], None, &p).await.unwrap();
    assert_eq!(files(), ["Brot.pdf", "Milch.pdf", "Scan 2.pdf"]);
    let _ = std::fs::remove_dir_all(&dir);
}
