//! Scan profiles in the app: choosing, editing, saving as JPEG, taking over ScanSnap Home's.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use lectoscan_app::core::{AppDirs, Core, import_views};
use lectoscan_app::i18n::Lang;
use lectoscan_app::profiles::{ColorMode, Format, Profile};
use lectoscan_app::scansnap_profiles::parse;
use lectoscan_app::settings::Settings;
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

fn temp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("lectoscan-profiles-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A core with a fake scanner, saving into `<dir>/out`, without cropping and turning (fast, and
/// the pages stay exactly as delivered).
async fn setup(name: &str) -> (Arc<Core>, FakeHandle, PathBuf) {
    let dir = temp(name);
    std::fs::write(dir.join("identity.json"), IDENTITY).unwrap();
    let (ep, h) = FakeScanner::start().await;
    let core = Arc::new(Core::with_endpoint(AppDirs { base: dir.clone() }, ep));
    let mut s = core.settings();
    s.folder = dir.join("out");
    s.crop = false;
    s.auto_rotate = false;
    core.set_settings(s).unwrap();
    (core, h, dir)
}

/// A portrait page of one colour, so pages can be told apart and a turn can be seen.
fn page(shade: u8) -> Vec<u8> {
    let img = image::RgbImage::from_pixel(400, 600, image::Rgb([shade, 255 - shade, 128]));
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90)
        .encode_image(&img)
        .unwrap();
    out
}

fn size(jpeg: &[u8]) -> (u32, u32) {
    let img = image::load_from_memory_with_format(jpeg, image::ImageFormat::Jpeg).unwrap();
    (img.width(), img.height())
}

fn set_format(core: &Core, format: Format) {
    let mut p = core.settings().active().unwrap().clone();
    p.format = format;
    core.save_profile(p).unwrap();
}

/// A settings file that fixes the language: the first profiles are named in it, and the tests must
/// not depend on the language of the machine they run on.
fn language_only(dir: &Path, lang: &str) {
    std::fs::write(
        dir.join("settings.json"),
        format!(r#"{{"language": "{lang}"}}"#),
    )
    .unwrap();
}

#[test]
fn a_new_core_starts_with_the_four_former_quick_choices() {
    let dir = temp("defaults");
    language_only(&dir, "de");
    let core = Core::new(AppDirs { base: dir.clone() });
    let s = core.settings();
    let names: Vec<&str> = s.profiles.iter().map(|p| p.name.as_str()).collect();
    // and the automatic profile, last
    assert_eq!(
        names,
        ["Dokument", "Grau", "Foto", "Einseitig", "Automatisch"]
    );
    assert!(s.profiles[4].automatic && s.profiles[..4].iter().all(|p| !p.automatic));
    assert_eq!(s.profile, s.profiles[0].id);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_first_profiles_are_named_in_the_chosen_language() {
    let dir = temp("defaults-en");
    language_only(&dir, "en");
    let s = Core::new(AppDirs { base: dir.clone() }).settings();
    let names: Vec<&str> = s.profiles.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(
        names,
        ["Document", "Gray", "Photo", "One-sided", "Automatic"]
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_old_settings_file_gets_profiles_once_and_keeps_its_values() {
    let dir = temp("old");
    std::fs::write(
        dir.join("settings.json"),
        r#"{"folder": "/scans", "dpi": 600, "color": true, "duplex": true, "ocr": false, "language": "de"}"#,
    )
    .unwrap();
    let core = Core::new(AppDirs { base: dir.clone() });
    let s = core.settings();
    assert_eq!(s.active().unwrap().name, "Foto");
    assert_eq!((s.dpi, s.ocr), (600, false));
    assert_eq!(s.folder, PathBuf::from("/scans"));
    // written at once: the ids stay the same at the next start
    let again = Core::new(AppDirs { base: dir.clone() }).settings();
    assert_eq!(again.profiles, s.profiles);
    assert_eq!(again.profile, s.profile);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn choosing_editing_moving_and_deleting_profiles() {
    let dir = temp("edit");
    let core = Core::new(AppDirs { base: dir.clone() });
    let ids: Vec<String> = core
        .settings()
        .profiles
        .iter()
        .map(|p| p.id.clone())
        .collect();

    // choosing one sets the scan values the next scan uses
    let s = core.select_profile(&ids[2]).unwrap();
    assert_eq!((s.profile.as_str(), s.dpi), (ids[2].as_str(), 600));
    assert!(core.select_profile("nope").is_err());

    // editing the active one reaches the scan values at once
    let mut p = s.active().unwrap().clone();
    p.dpi = 150;
    p.color = ColorMode::Gray;
    p.name = "  Fotos  ".into();
    let s = core.save_profile(p).unwrap();
    assert_eq!((s.dpi, s.color), (150, false));
    assert_eq!(s.active().unwrap().name, "Fotos");
    // editing another one leaves them alone
    let mut other = s.profiles[0].clone();
    other.dpi = 600;
    let s = core.save_profile(other).unwrap();
    assert_eq!(s.dpi, 150);

    // a new one (empty id) is added at the end with an id of its own
    let new = Profile {
        id: String::new(),
        name: "Quittungen".into(),
        duplex: false,
        ..s.active().unwrap().clone()
    };
    let s = core.save_profile(new).unwrap();
    assert_eq!(s.profiles.len(), 6);
    let added = s.profiles.last().unwrap();
    assert_eq!(added.name, "Quittungen");
    assert!(!added.id.is_empty() && !ids.contains(&added.id));
    assert_eq!(s.profile, ids[2], "adding does not change the choice");
    let empty = Profile {
        name: " ".into(),
        ..added.clone()
    };
    assert!(core.save_profile(empty).is_err(), "a name is needed");

    // moving
    let s = core.move_profile(&added.id, true).unwrap();
    assert_eq!(s.profiles[4].id, added.id);
    let s = core.move_profile(&s.profiles[0].id.clone(), true).unwrap();
    assert_eq!(s.profiles[0].id, ids[0], "the first stays first");

    // deleting the active one makes the first active, with its values
    let s = core.delete_profile(&ids[2]).unwrap();
    assert_eq!(s.profile, ids[0]);
    assert_eq!(s.dpi, 600);
    // the last one is never deleted
    for id in s.profiles.iter().skip(1).map(|p| p.id.clone()) {
        core.delete_profile(&id).unwrap();
    }
    assert_eq!(core.settings().profiles.len(), 1);
    assert!(core.delete_profile(&ids[0]).is_err());
    assert_eq!(core.settings().profiles.len(), 1);

    // everything survives a restart
    let again = Core::new(AppDirs { base: dir.clone() }).settings();
    assert_eq!(again, core.settings());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_switches_beside_the_document_change_the_active_profile() {
    let dir = temp("switches");
    let core = Core::new(AppDirs { base: dir.clone() });
    let mut s = core.settings();
    s.ocr = false;
    s.drop_blank = false;
    core.set_settings(s).unwrap();
    let s = core.settings();
    let p = s.active().unwrap();
    assert!(!p.ocr && !p.drop_blank);
    assert!(s.profiles[1].ocr, "the others keep theirs");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The page as a saved JPEG: as it is, with the scan's resolution (300 dpi) in the header.
fn marked(core: &Core, page: u64) -> Vec<u8> {
    let mut j = core.page_jpeg(page).unwrap().to_vec();
    lectoscan_doc::page::mark_dpi(&mut j, 300);
    j
}

#[tokio::test]
async fn jpeg_profiles_save_one_file_per_page_in_order() {
    let (core, h, dir) = setup("jpeg").await;
    set_format(&core, Format::Jpeg);
    h.pages(2);
    h.images(vec![page(10), page(80), page(160), page(240)], 400, 600);
    core.connect().await;
    let r = core.scan(Trigger::Pc).await;
    assert!(r.error.is_none(), "{:?}", r.error);
    assert_eq!(r.pages.len(), 4);
    let id: Vec<u64> = r.pages.iter().map(|p| p.id).collect();

    // three pages, the middle one turned a quarter
    let first = core
        .save_pdf(&[(id[2], 0), (id[0], 90), (id[1], 0)], Some("Fotos"))
        .await
        .unwrap()
        .path
        .unwrap();
    let out = dir.join("out");
    assert_eq!(first, out.join("Fotos_01.jpg"));
    let read = |n: &str| std::fs::read(out.join(n)).unwrap();
    assert_eq!(read("Fotos_01.jpg"), marked(&core, id[2]));
    assert_eq!(size(&read("Fotos_02.jpg")), (600, 400), "turned");
    assert_eq!(read("Fotos_03.jpg"), marked(&core, id[1]));
    for n in ["Fotos_01.jpg", "Fotos_02.jpg", "Fotos_03.jpg"] {
        assert_eq!(read(n)[13..18], [1, 0x01, 0x2c, 0x01, 0x2c], "{n}");
    }
    assert!(!out.join("Fotos.pdf").exists());

    // one page: the name itself; ".jpg" typed by the user is not doubled
    let one = core
        .save_pdf(&[(id[3], 0)], Some("Einzeln.jpg"))
        .await
        .unwrap()
        .path
        .unwrap();
    assert_eq!(one, out.join("Einzeln.jpg"));
    assert_eq!(size(&std::fs::read(&one).unwrap()), (400, 600));

    // the suggested number counts past the JPEG files
    let mut s = core.settings();
    s.name_pattern = "Fotos_{nr}".into();
    core.set_settings(s).unwrap();
    std::fs::write(out.join("Fotos_1.jpg"), b"x").unwrap();
    assert_eq!(core.suggested_name(&[]), "Fotos_2");

    // back to PDF: one file
    set_format(&core, Format::Pdf);
    let pdf = core
        .save_pdf(&[(id[3], 0)], Some("Brief"))
        .await
        .unwrap()
        .path
        .unwrap();
    assert_eq!(pdf, out.join("Brief.pdf"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn jpeg_pages_take_the_next_free_numbers_of_the_pattern() {
    let (core, h, dir) = setup("jpeg-nr").await;
    set_format(&core, Format::Jpeg);
    let mut s = core.settings();
    s.name_pattern = "Foto_{datum}_{nr}".into();
    core.set_settings(s).unwrap();
    h.pages(2);
    h.images(vec![page(10), page(80), page(160), page(240)], 400, 600);
    core.connect().await;
    let r = core.scan(Trigger::Pc).await;
    assert!(r.error.is_none(), "{:?}", r.error);
    let id: Vec<u64> = r.pages.iter().map(|p| p.id).collect();

    // number 2 is taken already: the pages take 1, 3 and 4, nothing is overwritten
    let out = dir.join("out");
    let name = core.suggested_name(&[]);
    let stem = name
        .strip_suffix("_1")
        .expect("the pattern starts at 1")
        .to_owned();
    std::fs::create_dir_all(&out).unwrap();
    std::fs::write(out.join(format!("{stem}_2.jpg")), b"old").unwrap();
    let first = core
        .save_pdf(&[(id[0], 0), (id[1], 0), (id[2], 0)], Some(&name))
        .await
        .unwrap()
        .path
        .unwrap();
    assert_eq!(first, out.join(format!("{stem}_1.jpg")));
    let read = |n: &str| std::fs::read(out.join(n)).unwrap();
    assert_eq!(read(&format!("{stem}_1.jpg")), marked(&core, id[0]));
    assert_eq!(read(&format!("{stem}_2.jpg")), b"old");
    assert_eq!(read(&format!("{stem}_3.jpg")), marked(&core, id[1]));
    assert_eq!(read(&format!("{stem}_4.jpg")), marked(&core, id[2]));
    assert!(!out.join(format!("{stem}_1_01.jpg")).exists());
    assert_eq!(core.suggested_name(&[]), format!("{stem}_5"));

    // one page: one file with the plain name
    let one = core
        .save_pdf(&[(id[3], 0)], Some(&core.suggested_name(&[])))
        .await
        .unwrap()
        .path
        .unwrap();
    assert_eq!(one, out.join(format!("{stem}_5.jpg")));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A ScanSnap Home profile file with made-up profiles.
fn scansnap_file() -> String {
    let el = |tag: &str, value: &str| format!(r#"<{tag} RESTRCTION="0" SET="0">{value}</{tag}>"#);
    let profile = |id: &str, name: &str, folder: &str, config: &[(&str, &str)]| {
        let config: String = config.iter().map(|(k, v)| el(k, v)).collect();
        format!(
            "<Profile><ProfileID>{id}</ProfileID>{}<Destination>{}{}</Destination>\
             <Config>{config}</Config></Profile>",
            el("ProfileName", name),
            el("Type", "0"),
            el("Folder", folder),
        )
    };
    format!(
        "\u{feff}<?xml version=\"1.0\" encoding=\"utf-8\"?>\r\n<ProfileRoot><Profiles>{}{}{}</Profiles>\
         </ProfileRoot>",
        profile(
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "Briefe",
            r"C:\Ablage\Test",
            &[
                ("Reso", "300"),
                ("ColMode", "0"),
                ("Format", "0"),
                ("TypFN", "0")
            ]
        ),
        profile(
            "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
            "Bilder",
            r"C:\Ablage\Test",
            &[("Reso", "1200"), ("ColMode", "1"), ("Format", "1")]
        ),
        // relative to ScanSnap Home's main folder, which is not known here
        profile(
            "cccccccccccccccccccccccccccccccc",
            "Belege",
            "Belege",
            &[("Reso", "300"), ("ColMode", "3")]
        ),
    )
}

fn write_scansnap_file(dir: &Path) -> PathBuf {
    let path = dir.join("PfuSsHome.xml");
    std::fs::write(&path, scansnap_file()).unwrap();
    path
}

#[test]
fn scansnap_home_notes_read_in_both_languages() {
    let de = import_views(Lang::De, parse(&scansnap_file(), None)).unwrap();
    let en = import_views(Lang::En, parse(&scansnap_file(), None)).unwrap();
    assert_eq!(de.len(), 3);
    assert_eq!(de[0].profile.name, "Briefe");
    // automatic colour is taken over as it is, black and white (code 3) with a note
    assert_eq!(de[0].profile.color, ColorMode::Auto);
    assert!(
        !de[0].notes.iter().any(|n| n.contains("Farb")),
        "{:?}",
        de[0].notes
    );
    assert_eq!(de[2].profile.color, ColorMode::BlackWhite);
    assert!(
        de[2].notes.iter().any(|n| n.contains("Als Schwarzweiß")),
        "{:?}",
        de[2].notes
    );
    assert!(
        en[2].notes.iter().any(|n| n.contains("black and white")),
        "{:?}",
        en[2].notes
    );
    assert!(de[1].notes.iter().any(|n| n.contains("1200 dpi")));
    assert!(
        en[1]
            .notes
            .iter()
            .any(|n| n.contains("rounded up to 600 dpi"))
    );
    assert_eq!(de[1].profile.format, Format::Jpeg);
    // no placeholder left unfilled
    for n in de.iter().chain(&en).flat_map(|v| &v.notes) {
        assert!(!n.contains('{'), "{n}");
    }
    // not installed, or a broken file: a plain message
    let missing = import_views(
        Lang::De,
        Err(lectoscan_app::scansnap_profiles::ImportError::NotInstalled),
    );
    assert!(missing.unwrap_err().contains("ScanSnap Home"));
    let broken = import_views(Lang::En, parse("<nope/>", None)).unwrap_err();
    assert!(broken.contains("damaged"), "{broken}");
}

#[test]
fn imported_profiles_replace_or_join_mine_with_new_ids() {
    let dir = temp("import");
    let xml = write_scansnap_file(&dir);
    let core = Core::new(AppDirs {
        base: dir.join("app"),
    })
    .with_scansnap_file(xml.clone());
    let mut s = core.settings();
    s.folder = dir.join("mine");
    core.set_settings(s).unwrap();
    let found = core.read_scansnap_profiles().unwrap();
    assert_eq!(found.len(), 3);
    // a folder ScanSnap Home keeps below its main folder goes below the folder in use
    assert_eq!(found[2].profile.folder, dir.join("mine").join("Belege"));
    assert_eq!(found[0].profile.folder, PathBuf::from(r"C:\Ablage\Test"));
    let offered: Vec<Profile> = found.iter().map(|v| v.profile.clone()).collect();
    let before = core.settings();

    // added after mine; the choice stays
    let s = core.apply_import(offered.clone(), false).unwrap();
    assert_eq!(s.profiles.len(), 8);
    assert_eq!(s.profile, before.profile);
    assert_eq!(s.profiles[5].name, "Briefe");
    assert_ne!(s.profiles[5].id, offered[0].id, "new ids");

    // replacing: only theirs (and Lectoscan's automatic profile), the first is active and its
    // values are the scan values
    let s = core.apply_import(offered.clone(), true).unwrap();
    let names: Vec<&str> = s.profiles.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names[..3], ["Briefe", "Bilder", "Belege"]);
    assert!(s.profiles.len() == 4 && s.profiles[3].automatic);
    assert_eq!(s.profile, s.profiles[0].id);
    assert_eq!(s.folder, PathBuf::from(r"C:\Ablage\Test"));
    assert_eq!(s.dpi, 300);
    assert!(
        s.profiles
            .iter()
            .all(|p| !offered.iter().any(|o| o.id == p.id))
    );
    // and nothing in ScanSnap Home's file changed
    assert_eq!(std::fs::read_to_string(&xml).unwrap(), scansnap_file());
    assert!(core.apply_import(Vec::new(), true).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn settings_written_now_still_load_in_the_shape_older_versions_know() {
    // an older version reads the flat values: they are those of the active profile
    let dir = temp("shape");
    let core = Core::new(AppDirs { base: dir.clone() });
    let photo = core.settings().profiles[2].id.clone();
    core.select_profile(&photo).unwrap();
    let v: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("settings.json")).unwrap()).unwrap();
    assert_eq!(v["dpi"], 600);
    assert_eq!(v["profile"], photo.as_str());
    assert_eq!(Settings::load(&dir).dpi, 600);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Two profiles with their own folder, name and format; returns their ids (A first, active).
fn two_profiles(core: &Core, dir: &Path) -> (String, String) {
    let base = core.settings().active().unwrap().clone();
    let a = Profile {
        id: String::new(),
        name: "A".into(),
        folder: dir.join("a"),
        name_pattern: "Alpha {nr}".into(),
        format: Format::Pdf,
        ocr: false,
        drop_blank: true,
        ..base.clone()
    };
    let b = Profile {
        id: String::new(),
        name: "B".into(),
        folder: dir.join("b"),
        name_pattern: "Beta {nr}".into(),
        format: Format::Jpeg,
        drop_blank: false,
        ..base
    };
    core.save_profile(a).unwrap();
    let s = core.save_profile(b).unwrap();
    let id = |name: &str| {
        s.profiles
            .iter()
            .find(|p| p.name == name)
            .map(|p| p.id.clone())
            .unwrap()
    };
    let (a, b) = (id("A"), id("B"));
    core.select_profile(&a).unwrap();
    (a, b)
}

#[tokio::test]
async fn a_scan_bound_to_a_profile_saves_with_it_after_switching() {
    let (core, _h, dir) = setup("bound").await;
    let (a, b) = two_profiles(&core, &dir);
    let r = core.scan(Trigger::Button).await;
    assert!(r.error.is_none(), "{:?}", r.error);
    assert_eq!(r.profile, a, "the scan names the profile it was made with");
    // the main window switches to B before the small window saves
    core.select_profile(&b).unwrap();
    let (p, gone) = core.bound_profile(&r.profile);
    assert!(!gone);
    assert_eq!(p.id, a);
    assert!(p.drop_blank);
    assert_eq!(core.suggested_name_for(&p, &[]), "Alpha 1");
    let order: Vec<(u64, u16)> = r.pages.iter().map(|p| (p.id, 0)).collect();
    let path = core.save_as(&order, None, &p).await.unwrap().path.unwrap();
    assert_eq!(path, dir.join("a").join("Alpha 1.pdf"));
    assert!(!dir.join("b").exists(), "nothing lands in B's folder");
    // B stays the active profile
    assert_eq!(core.settings().profile, b);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_deleted_profile_falls_back_to_the_active_one() {
    let (core, _h, dir) = setup("bound-gone").await;
    let (a, b) = two_profiles(&core, &dir);
    let r = core.scan(Trigger::Button).await;
    assert_eq!(r.profile, a);
    core.select_profile(&b).unwrap();
    core.delete_profile(&a).unwrap();
    let (p, gone) = core.bound_profile(&r.profile);
    assert!(gone, "the caller says so");
    assert_eq!(p.id, b);
    let order: Vec<(u64, u16)> = r.pages.iter().map(|p| (p.id, 0)).collect();
    let path = core
        .save_as(&order, Some("Rest"), &p)
        .await
        .unwrap()
        .path
        .unwrap();
    assert_eq!(path, dir.join("b").join("Rest_01.jpg"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn photo_enhancement_improves_faded_photos_only_when_enabled_on_photo_profiles() {
    let (core, h, dir) = setup("photo-enhance").await;
    let faded = image::RgbImage::from_fn(240, 180, |x, y| {
        let (fx, fy) = (x as f32 / 240.0, y as f32 / 180.0);
        let orig: [f32; 3] = if y < 70 {
            if (fx - 0.5).hypot((fy - 0.18) * 1.5) < 0.14 {
                [242.0, 242.0, 244.0]
            } else {
                [90.0, 155.0, 225.0]
            }
        } else if y < 115 && x < 90 {
            [200.0, 72.0, 60.0]
        } else if y < 115 && x < 160 {
            [132.0, 132.0, 132.0]
        } else if y < 115 {
            [14.0, 16.0, 15.0]
        } else {
            [70.0, 142.0, 56.0]
        };
        image::Rgb([
            (48.0 + 0.68 * orig[0]).round() as u8,
            (44.0 + 0.65 * orig[1]).round() as u8,
            (28.0 + 0.50 * orig[2]).round() as u8,
        ])
    });
    let mut raw = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut raw, 92)
        .encode_image(&faded)
        .unwrap();
    h.images(vec![raw.clone(), raw.clone()], 240, 180);
    core.connect().await;

    // Foto profile with enhance_photos off (default): scanner's JPEG stays as delivered
    let mut foto = core.settings().profiles[2].clone();
    assert!(!foto.enhance_photos);
    foto.crop = false;
    foto.auto_rotate = false;
    foto.duplex = false;
    core.save_profile(foto.clone()).unwrap();
    core.select_profile(&foto.id).unwrap();
    h.pages(1);
    let r = core.scan(Trigger::Pc).await;
    assert!(r.error.is_none(), "{:?}", r.error);
    assert_eq!(core.page_jpeg(r.pages[0].id).unwrap(), raw);

    // Foto profile with enhance_photos on: neutral grey patch loses much of its yellow cast
    foto.enhance_photos = true;
    core.save_profile(foto.clone()).unwrap();
    h.pages(1);
    let r = core.scan(Trigger::Pc).await;
    assert!(r.error.is_none(), "{:?}", r.error);
    let enhanced_jpeg = core.page_jpeg(r.pages[0].id).unwrap();
    assert_ne!(enhanced_jpeg, raw);
    let enhanced = image::load_from_memory_with_format(&enhanced_jpeg, image::ImageFormat::Jpeg)
        .unwrap()
        .to_rgb8();
    let before = faded.get_pixel(125, 92).0;
    let after = enhanced.get_pixel(125, 92).0;
    assert!(
        after[0].abs_diff(after[2]) < before[0].abs_diff(before[2]),
        "grey cast did not shrink: {before:?} -> {after:?}"
    );

    // Document profile: never enhanced even when enhance_photos is set
    let mut doc = core.settings().profiles[0].clone();
    doc.crop = false;
    doc.auto_rotate = false;
    doc.duplex = false;
    doc.clean_background = Some(false);
    doc.remove_holes = Some(false);
    doc.enhance_photos = true;
    core.save_profile(doc.clone()).unwrap();
    core.select_profile(&doc.id).unwrap();
    h.pages(1);
    let r = core.scan(Trigger::Pc).await;
    assert!(r.error.is_none(), "{:?}", r.error);
    assert_eq!(core.page_jpeg(r.pages[0].id).unwrap(), raw);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn email_recipients_load_copy_import_and_stay_out_of_logs() {
    let dir = temp("recipients");
    let open = || Core::new(AppDirs { base: dir.clone() });
    let old = r#"{"profiles":[{"id":"letters","name":"Letters","after_save":"email"}]}"#;
    std::fs::write(dir.join("settings.json"), old).unwrap();
    let core = open();
    let mut p = core.settings().profiles[0].clone();
    assert_eq!(p.name, "Letters");
    assert!(p.email_to.is_empty());
    p.email_to = "bad address".into();
    assert!(core.save_profile(p.clone()).is_err());
    p.email_to = "one@example.org; two@example.org".into();
    core.save_profile(p.clone()).unwrap();
    assert_eq!(open().settings().profiles[0].email_to, p.email_to);
    p.id.clear();
    p.name = "Copy".into();
    let copied = core.save_profile(p.clone()).unwrap();
    assert!(
        copied
            .profiles
            .iter()
            .any(|q| q.name == "Copy" && q.email_to == p.email_to)
    );
    let imported = core.apply_import(vec![p.clone()], true).unwrap();
    assert_eq!(imported.profiles[0].email_to, p.email_to);
    for c in [core, open()] {
        c.log().warn("one@example.org and TWO@example.org");
        assert!(!c.log().text().contains('@'));
        let log =
            std::fs::read_to_string(dir.join("logs").join(lectoscan_app::diag::FILE_NAME)).unwrap();
        assert!(!log.contains('@'));
        assert!(
            !c.diagnostics(&lectoscan_app::diag::Environment {
                os: "Test".into(),
                webview: None
            })
            .contains("example.org")
        );
    }
    let _ = std::fs::remove_dir_all(dir);
}
