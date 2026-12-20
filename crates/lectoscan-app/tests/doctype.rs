//! The automatic profile end to end with the test scanner: a stack of made-up sheets (a business
//! card, a till receipt, a letter, a photo, separated by blank sheets) is scanned once, each
//! document recognised by its paper and saved with the profile for its kind: its folder, name
//! pattern, format and colour mode.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use image::{Rgb, RgbImage};
use lectoscan_app::core::{AppDirs, Core, save_order};
use lectoscan_app::profiles::{ColorMode, Format, Profile, Split, UseFor, new_id};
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

/// Pixels per mm at 300 dpi.
const PX_MM: f32 = 300.0 / 25.4;
/// The feeder is 221 mm wide.
const SCAN_W: u32 = 2608;
/// The feeder's grey around the paper.
const FEEDER: u8 = 238;

fn px(mm: f32) -> u32 {
    (mm * PX_MM).round() as u32
}

/// What is printed on a sheet.
#[derive(Clone, Copy)]
enum Print {
    /// Nothing: a blank side.
    Blank,
    /// Lines of dark print.
    Text,
    /// A photo print without a border: a coloured gradient with texture.
    Photo,
}

/// A scan like the iX1600's: the grey feeder, a white sheet of `w` x `h` mm in it turned by half a
/// degree, with a thin shadow outline and `print` on it.
fn scan(w: f32, h: f32, print: Print) -> Vec<u8> {
    let (sw, sh) = (px(w) as f32, px(h) as f32);
    let height = px(h) + 240;
    let (c, s) = (0.5f32.to_radians().cos(), 0.5f32.to_radians().sin());
    let (cx, cy) = (SCAN_W as f32 / 2.0, height as f32 / 2.0);
    let img = RgbImage::from_fn(SCAN_W, height, |x, y| {
        let (dx, dy) = (x as f32 - cx, y as f32 - cy);
        let (u, v) = (dx * c + dy * s, -dx * s + dy * c);
        let (hw, hh) = (sw / 2.0, sh / 2.0);
        if u.abs() > hw || v.abs() > hh {
            return Rgb([FEEDER; 3]);
        }
        if hw - u.abs() < 2.5 || hh - v.abs() < 2.5 {
            return Rgb([185; 3]);
        }
        // position on the sheet, from its top left corner
        let (px_, py) = (u + hw, v + hh);
        match print {
            Print::Blank => Rgb([250; 3]),
            Print::Text => {
                let margin = (sw * 0.12).min(10.0 * PX_MM);
                let inside = px_ > margin && px_ < sw - margin && py > margin && py < sh - margin;
                let line = (py as u32 / 6) % 9 < 3 && !(px_ as u32 / 5).is_multiple_of(4);
                if inside && line {
                    Rgb([30; 3])
                } else {
                    Rgb([250; 3])
                }
            }
            Print::Photo => {
                let t = (px_ + py) / (sw + sh);
                let noise = ((x * 7 + y * 13) % 23) as f32;
                Rgb([
                    (60.0 + 120.0 * t + noise) as u8,
                    (90.0 + 80.0 * (1.0 - t) + noise) as u8,
                    (140.0 - 60.0 * t + noise) as u8,
                ])
            }
        }
    });
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90)
        .encode_image(&img)
        .unwrap();
    out
}

/// A sheet: front and back.
fn sheet(w: f32, h: f32, front: Print) -> (Vec<u8>, Vec<u8>) {
    (scan(w, h, front), scan(w, h, Print::Blank))
}

fn card() -> (Vec<u8>, Vec<u8>) {
    sheet(85.0, 55.0, Print::Text)
}
fn receipt() -> (Vec<u8>, Vec<u8>) {
    sheet(80.0, 180.0, Print::Text)
}
fn letter() -> (Vec<u8>, Vec<u8>) {
    sheet(210.0, 297.0, Print::Text)
}
fn photo() -> (Vec<u8>, Vec<u8>) {
    sheet(150.0, 100.0, Print::Photo)
}
/// A separator: blank on both sides.
fn separator() -> (Vec<u8>, Vec<u8>) {
    sheet(210.0, 297.0, Print::Blank)
}

fn profile(name: &str, use_for: UseFor, folder: &Path, pattern: &str) -> Profile {
    Profile {
        id: new_id(),
        name: name.into(),
        folder: folder.to_path_buf(),
        name_pattern: pattern.into(),
        ocr: false,
        use_for: Some(use_for),
        ..Profile::default()
    }
}

/// A core talking to the test scanner with the profiles "Briefe" (documents), "Quittungen"
/// (receipts, grey), "Visitenkarten" (business cards), "Fotos" (photos, JPEG) and the automatic
/// one, which is active. Returns the core, the scanner and the folder.
async fn setup(name: &str) -> (Arc<Core>, FakeHandle, PathBuf) {
    let dir = std::env::temp_dir().join(format!("lectoscan-doctype-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("identity.json"), IDENTITY).unwrap();
    let (ep, h) = FakeScanner::start().await;
    let core = Arc::new(Core::with_endpoint(AppDirs { base: dir.clone() }, ep));
    let mut s = core.settings();
    let auto = s
        .profiles
        .iter()
        .find(|p| p.automatic)
        .cloned()
        .expect("the automatic profile is there from the start");
    let out = dir.join("out");
    s.profiles = vec![
        profile(
            "Briefe",
            UseFor::Documents,
            &out.join("briefe"),
            "Brief {nr}",
        ),
        Profile {
            color: ColorMode::Gray,
            ..profile(
                "Quittungen",
                UseFor::Receipts,
                &out.join("belege"),
                "Beleg {nr}",
            )
        },
        profile(
            "Visitenkarten",
            UseFor::Cards,
            &out.join("karten"),
            "Karte {nr}",
        ),
        Profile {
            format: Format::Jpeg,
            ..profile("Fotos", UseFor::Photos, &out.join("fotos"), "Foto {nr}")
        },
        auto.clone(),
    ];
    // the scan values mirror the active profile: take them from the new list
    let first = s.profiles[0].id.clone();
    s.select(&first);
    core.set_settings(s).unwrap();
    core.select_profile(&auto.id).unwrap();
    (core, h, dir)
}

/// Feeds the sheets once and scans them; returns the pages kept for saving (blank pages left
/// out, as the windows save them) and the scan's profile.
async fn scan_stack(
    core: &Core,
    h: &FakeHandle,
    sheets: Vec<(Vec<u8>, Vec<u8>)>,
) -> (Vec<(u64, u16)>, Profile) {
    h.pages(sheets.len() as u32);
    h.images(
        sheets.into_iter().flat_map(|(f, b)| [f, b]).collect(),
        SCAN_W,
        3800,
    );
    core.connect().await;
    let r = core.scan(Trigger::Pc).await;
    assert!(r.error.is_none(), "{:?}", r.error);
    let (p, gone) = core.bound_profile(&r.profile);
    assert!(!gone && p.automatic);
    (save_order(&r.pages, p.drop_blank), p)
}

/// The files in `dir`, sorted.
fn files(dir: &Path) -> Vec<String> {
    let mut out: Vec<String> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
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
async fn a_mixed_stack_goes_to_the_profile_for_each_kind() {
    let (core, h, dir) = setup("mixed").await;
    let s = core.settings();
    assert_eq!(s.dpi, 300);
    let (order, auto) = scan_stack(
        &core,
        &h,
        vec![
            card(),
            separator(),
            receipt(),
            separator(),
            letter(),
            letter(),
            separator(),
            photo(),
        ],
    )
    .await;
    let docs = core.auto_docs(&auto, &ids(&order));
    let kinds: Vec<&str> = docs.iter().map(|d| d.kind).collect();
    assert_eq!(kinds, ["card", "receipt", "document", "photo"], "{docs:?}");
    let profiles: Vec<&str> = docs.iter().map(|d| d.profile_name.as_str()).collect();
    assert_eq!(profiles, ["Visitenkarten", "Quittungen", "Briefe", "Fotos"]);
    assert_eq!(docs[2].pages.len(), 2, "the letter's two fronts");
    assert_eq!(core.part_sizes(&ids(&order)), [1, 1, 2, 1]);
    // the log names the kinds, never a profile's name
    let log = core.log().lines().join("\n");
    assert!(
        log.contains(
            "automatic profile: 4 documents recognised: business card, receipt, document, photo"
        ),
        "{log}"
    );
    assert!(
        !log.contains("Quittungen") && !log.contains("Visitenkarten"),
        "{log}"
    );

    let saved = core.save_parts_as(&order, None, &auto).await.unwrap();
    assert!(saved.error.is_none(), "{:?}", saved.error);
    assert_eq!(saved.parts.len(), 4);
    assert_eq!(saved.done.len(), order.len());
    let out = dir.join("out");
    assert_eq!(files(&out.join("karten")), ["Karte 1.pdf"]);
    assert_eq!(files(&out.join("belege")), ["Beleg 1.pdf"]);
    assert_eq!(files(&out.join("briefe")), ["Brief 1.pdf"]);
    assert_eq!(files(&out.join("fotos")), ["Foto 1.jpg"]);
    // the receipts profile saves grey: its page was prepared again for it
    let pdf = String::from_utf8_lossy(&std::fs::read(out.join("belege/Beleg 1.pdf")).unwrap())
        .into_owned();
    assert!(
        pdf.contains("/DeviceGray") && !pdf.contains("/DeviceRGB"),
        "receipt not grey"
    );
    let pdf = String::from_utf8_lossy(&std::fs::read(out.join("briefe/Brief 1.pdf")).unwrap())
        .into_owned();
    assert!(pdf.contains("/Count 2"), "the letter has both pages");
    // each document is in the recently saved list with its own profile
    let recent: Vec<String> = core.recent().iter().map(|e| format!("{e:?}")).collect();
    assert_eq!(recent.len(), 4);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_profile_chosen_by_hand_wins() {
    let (core, h, dir) = setup("choice").await;
    let (order, auto) = scan_stack(&core, &h, vec![receipt(), separator(), card()]).await;
    let docs = core.auto_docs(&auto, &ids(&order));
    assert_eq!(docs.len(), 2);
    let letters = core.settings().profiles[0].clone();
    assert_eq!(letters.name, "Briefe");
    // the receipt goes to the letters instead
    let choices = vec![(docs[0].pages[0], letters.id.clone())];
    let saved = core.save_auto(&order, auto, &choices).await.unwrap();
    assert_eq!(saved.parts.len(), 2);
    let out = dir.join("out");
    assert_eq!(files(&out.join("briefe")), ["Brief 1.pdf"]);
    assert!(files(&out.join("belege")).is_empty());
    assert_eq!(files(&out.join("karten")), ["Karte 1.pdf"]);
    // the letters profile keeps colour
    let pdf = String::from_utf8_lossy(&std::fs::read(out.join("briefe/Brief 1.pdf")).unwrap())
        .into_owned();
    assert!(pdf.contains("/DeviceRGB"));
    assert!(
        core.log()
            .lines()
            .iter()
            .any(|l| l.contains("(1 with another profile, chosen by hand)"))
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn without_a_profile_for_a_kind_the_documents_profile_saves_it() {
    let (core, h, dir) = setup("fallback").await;
    // no profile for photos; two for receipts: the first takes them
    let mut s = core.settings();
    s.profiles.retain(|p| p.use_for != Some(UseFor::Photos));
    let mut second = s.profiles[1].clone();
    second.id = new_id();
    second.name = "Kassenzettel".into();
    second.folder = dir.join("out").join("zettel");
    s.profiles.insert(2, second);
    core.set_settings(s).unwrap();
    let (order, auto) = scan_stack(&core, &h, vec![photo(), separator(), receipt()]).await;
    let docs = core.auto_docs(&auto, &ids(&order));
    let found: Vec<(&str, &str)> = docs
        .iter()
        .map(|d| (d.kind, d.profile_name.as_str()))
        .collect();
    assert_eq!(found, [("photo", "Briefe"), ("receipt", "Quittungen")]);
    core.save_parts_as(&order, None, &auto).await.unwrap();
    let out = dir.join("out");
    assert_eq!(files(&out.join("briefe")), ["Brief 1.pdf"]);
    assert_eq!(files(&out.join("belege")), ["Beleg 1.pdf"]);
    assert!(files(&out.join("zettel")).is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn the_automatic_profile_splits_further_as_the_chosen_profile_says() {
    let (core, h, dir) = setup("split").await;
    // receipts one per sheet: a pile of them without separators becomes one PDF each
    let mut s = core.settings();
    s.profiles[1].split = Split::Sheet;
    core.set_settings(s).unwrap();
    let (order, auto) = scan_stack(&core, &h, vec![receipt(), receipt(), receipt()]).await;
    let docs = core.auto_docs(&auto, &ids(&order));
    assert_eq!(
        docs.len(),
        1,
        "no separator: one document of the automatic profile"
    );
    assert_eq!(docs[0].kind, "receipt");
    let saved = core.save_parts_as(&order, None, &auto).await.unwrap();
    assert_eq!(saved.parts.len(), 3);
    assert_eq!(
        files(&dir.join("out").join("belege")),
        ["Beleg 1.pdf", "Beleg 2.pdf", "Beleg 3.pdf"]
    );
    let _ = std::fs::remove_dir_all(&dir);
}
