//! A stack of letters without separator sheets, split by what is printed on the pages: end to end
//! with the test scanner and the system's text recognition. The letters are made up.

use std::path::Path;

use lectoscan_app::core::{AppDirs, Core, save_order};
use lectoscan_app::profiles::Split;
use lectoscan_net::Trigger;
use lectoscan_net::fake::FakeScanner;

#[allow(dead_code)]
#[path = "../../../tools/lectoscan-cli/examples/test-pages/draw.rs"]
mod draw;

const IDENTITY: &str = r#"{
  "host_id": "1122334455667788",
  "host_mac": "020000000001",
  "host_port": 0,
  "json_calls": [
    {"sub": "0x0410", "request": {"current_user_id": "user-1"}},
    {"sub": "0x0610", "request": {"prof_id": "prof-1"}}
  ]
}"#;

const W: u32 = 2480;
const H: u32 = 3508;

/// An A4 page at 300 dpi: `head` lines from the top, body text, `foot` at the bottom.
fn page(head: &[&str], body: usize, foot: &str) -> Vec<u8> {
    printed(head, body, foot, [25; 3])
}

fn printed(head: &[&str], body: usize, foot: &str, ink: draw::Color) -> Vec<u8> {
    use draw::{Anchor, Canvas, Face, Fonts};
    let fonts = Fonts::load();
    let face = Face::new(&fonts.regular, 11.0 / 72.0 * 300.0);
    let mut c = Canvas::new(W, H, [246; 3]);
    let mut y = 250.0;
    let mut line = |text: &str| {
        c.text(300.0, y, text, face, ink, Anchor::LeftTop);
        y += face.px * 1.6;
    };
    head.iter().for_each(|t| line(t));
    for _ in 0..body {
        line("Vielen Dank für Ihre Nachricht, die wir gerne beantworten möchten.");
    }
    c.text(1100.0, 3250.0, foot, face, ink, Anchor::LeftTop);
    lectoscan_doc::page::encode_rgb(&c.img, 85).unwrap()
}

fn letter(sender: &str, date: &str, subject: &str, foot: &str) -> Vec<u8> {
    let street = format!("{sender}, Beispielweg 12, 12345 Musterstadt");
    let place = format!("Musterstadt, {date}");
    let head = [
        street.as_str(),
        "",
        "Erika Mustermann",
        "Am Beispielhang 7",
        "54321 Beispielhausen",
        "",
        place.as_str(),
        "",
        subject,
        "",
        "Sehr geehrte Frau Mustermann,",
    ];
    page(&head, 12, foot)
}

fn counts(dir: &Path) -> Vec<usize> {
    let mut files: Vec<_> = std::fs::read_dir(dir).unwrap().flatten().collect();
    files.sort_by_key(|e| e.file_name());
    let count = |e: &std::fs::DirEntry| {
        let pdf = String::from_utf8_lossy(&std::fs::read(e.path()).unwrap()).into_owned();
        let n = pdf.split("/Count ").nth(1).unwrap();
        n.split(|c: char| !c.is_ascii_digit())
            .next()
            .unwrap()
            .parse()
            .unwrap()
    };
    files.iter().map(count).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn letters_are_told_apart_and_none_is_torn() {
    if !lectoscan_doc::ocr::available() {
        eprintln!("no text recognition: test skipped");
        return;
    }
    let dir = std::env::temp_dir().join(format!("lectoscan-split-text-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("identity.json"), IDENTITY).unwrap();
    let (ep, h) = FakeScanner::start().await;
    let core = Core::with_endpoint(AppDirs { base: dir.clone() }, ep);
    let mut p = core.settings().active().cloned().unwrap();
    p.folder = dir.join("out");
    p.name_pattern = "Scan {nr}".into();
    p.ocr = false;
    p.split = Split::Content;
    core.save_profile(p).unwrap();

    let blank = || page(&[], 0, "");
    let sheets = [
        // three numbered pages on two sheets
        letter(
            "Musterwerke GmbH",
            "3. Dezember 2026",
            "Ihre Rechnung Nr. 4711",
            "Seite 1 von 3",
        ),
        page(&[], 20, "Seite 2 von 3"),
        page(&[], 9, "Seite 3 von 3"),
        blank(),
        // one page without a number
        letter(
            "Beispielbank AG",
            "10. Dezember 2026",
            "Kündigung Ihres Vertrags",
            "",
        ),
        blank(),
        // two sheets without numbers
        letter(
            "Stadtwerke Musterstadt GmbH",
            "12. Dezember 2026",
            "Ihre Rechnung Nr. 815",
            "",
        ),
        blank(),
        page(&["Der Betrag wird am 20. Dezember 2026 abgebucht."], 10, ""),
        blank(),
    ];
    h.pages(5);
    h.images(sheets.to_vec(), W, H);
    core.connect().await;
    let r = core.scan(Trigger::Pc).await;
    assert_eq!(r.error, None);
    let order = save_order(&r.pages, true);
    assert_eq!(order.len(), 6, "the blank backs stay out");
    core.save_parts(&order, None).await.unwrap();
    let log = std::fs::read_to_string(dir.join("logs/lectoscan.log")).unwrap();
    let told: Vec<&str> = log.lines().filter(|l| l.contains("split by")).collect();
    assert_eq!(counts(&dir.join("out")), [3, 1, 2], "{told:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_sheet_with_pale_print_only_is_no_separator() {
    if !lectoscan_doc::ocr::available() {
        eprintln!("no text recognition: test skipped");
        return;
    }
    let dir = std::env::temp_dir().join(format!("lectoscan-split-pale-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("identity.json"), IDENTITY).unwrap();
    let (ep, h) = FakeScanner::start().await;
    let core = Core::with_endpoint(AppDirs { base: dir.clone() }, ep);
    let mut p = core.settings().active().cloned().unwrap();
    // every page is to be kept
    p.drop_blank = false;
    p.split = Split::Separator;
    core.save_profile(p).unwrap();
    let mut all = core.settings();
    all.profiles.iter_mut().for_each(|p| p.drop_blank = false);
    core.set_settings(all).unwrap();
    h.pages(2);
    let blank = page(&[], 0, "");
    let pale = printed(&[], 9, "", [195; 3]);
    h.images(vec![page(&[], 9, ""), blank.clone(), pale, blank], W, H);
    core.connect().await;
    let r = core.scan(Trigger::Pc).await;
    assert_eq!(
        (r.error, r.pages.len()),
        (None, 4),
        "nothing is thrown away"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
