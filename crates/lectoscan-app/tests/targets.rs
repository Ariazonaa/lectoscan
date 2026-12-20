//! Several targets per profile, end to end with the test scanner: every folder gets the same
//! file, a folder that fails does not stop the others, the list of recently saved documents
//! names every file, JPEG files and split scans go everywhere too, and the targets ticked after
//! the scan are used and remembered. Every folder is a temporary one.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use lectoscan_app::core::{AppDirs, Core};
use lectoscan_app::i18n::{Lang, set_language};
use lectoscan_app::profiles::{Destination, Format, Profile, SaveTarget, Split};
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
    let d = std::env::temp_dir().join(format!("lectoscan-targets-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A core talking to the test scanner; the active profile saves without cropping, turning and
/// text recognition (fast), named `Scan {nr}`, into the folders `folders` (below the temporary
/// folder).
async fn setup(name: &str, folders: &[&str]) -> (Arc<Core>, FakeHandle, PathBuf) {
    set_language(Lang::De);
    let dir = temp(name);
    std::fs::write(dir.join("identity.json"), IDENTITY).unwrap();
    let (ep, h) = FakeScanner::start().await;
    let core = Arc::new(Core::with_endpoint(AppDirs { base: dir.clone() }, ep));
    let mut p = core.settings().active().cloned().unwrap();
    p.name_pattern = "Scan {nr}".into();
    p.ocr = false;
    p.crop = false;
    p.auto_rotate = false;
    p.drop_blank = false;
    p.set_targets(
        folders
            .iter()
            .map(|f| SaveTarget::folder(dir.join(f)))
            .collect(),
    );
    core.save_profile(p).unwrap();
    (core, h, dir)
}

/// Scans `sheets` sheets (both sides); returns the pages in order, unturned.
async fn scan(core: &Core, h: &FakeHandle, sheets: u32) -> Vec<(u64, u16)> {
    h.pages(sheets);
    core.connect().await;
    let r = core.scan(Trigger::Pc).await;
    assert!(r.error.is_none(), "{:?}", r.error);
    r.pages.iter().map(|p| (p.id, 0)).collect()
}

/// The file names in `dir`, sorted.
fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .map(|d| {
            d.filter_map(Result::ok)
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

fn active(core: &Core) -> Profile {
    core.settings().active().cloned().unwrap()
}

#[tokio::test]
async fn every_folder_gets_the_same_pdf_and_the_list_names_them_all() {
    let (core, h, dir) = setup("two", &["nas", "lokal"]).await;
    let order = scan(&core, &h, 1).await;
    let saved = core.save_pdf(&order, None).await.unwrap();
    let main = saved.path.clone().unwrap();
    assert_eq!(main.parent(), Some(dir.join("nas").as_path()));
    assert_eq!(saved.copies.len(), 1);
    let copy = &saved.copies[0];
    assert_eq!(copy.parent(), Some(dir.join("lokal").as_path()));
    assert_eq!(
        copy.file_name(),
        main.file_name(),
        "the same name everywhere"
    );
    assert_eq!(std::fs::read(&main).unwrap(), std::fs::read(copy).unwrap());
    assert!(saved.target_errors.is_empty() && saved.note().is_none());
    // the list of recently saved documents: the main file, and the copy
    let recent = core.recent();
    assert_eq!(recent.len(), 1);
    assert_eq!(recent[0].entry.files, vec![main.clone()]);
    assert_eq!(recent[0].entry.copies, vec![copy.clone()]);
    assert_eq!(recent[0].entry.destination, Destination::Folder);
    assert_eq!(recent[0].folder, dir.join("nas").display().to_string());
    // the number counts on in the main folder
    let order = scan(&core, &h, 1).await;
    let next = core.save_pdf(&order, None).await.unwrap();
    assert_ne!(next.path.unwrap().file_name(), main.file_name());
    assert_eq!(names(&dir.join("nas")), names(&dir.join("lokal")));
    // the log tells the copies by count
    let log = core.log().lines().join("\n");
    assert!(log.contains("a copy into 1 more folders"), "{log}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_folder_that_fails_does_not_stop_the_others() {
    let (core, h, dir) = setup("one-fails", &["nas", "lokal"]).await;
    // the NAS is gone: a file is in the way of its folder
    std::fs::write(dir.join("nas"), b"not a folder").unwrap();
    let order = scan(&core, &h, 1).await;
    let saved = core.save_pdf(&order, Some("Brief")).await.unwrap();
    assert_eq!(saved.path, Some(dir.join("lokal").join("Brief.pdf")));
    assert!(saved.copies.is_empty());
    assert_eq!(saved.target_errors.len(), 1);
    let note = saved.note().unwrap();
    assert!(note.starts_with("Nicht überall gespeichert:"), "{note}");
    assert!(
        note.contains(&dir.join("nas").display().to_string()),
        "{note}"
    );
    // under the windows' title "Nicht überall gespeichert" the lead-in is not said twice
    let shown = saved.window_note().unwrap();
    assert!(!shown.contains("Nicht überall"), "{shown}");
    assert!(
        shown.contains(&dir.join("nas").display().to_string()),
        "{shown}"
    );
    // listed with the file that was written
    let recent = core.recent();
    assert_eq!(
        recent[0].entry.files,
        vec![dir.join("lokal").join("Brief.pdf")]
    );
    // every folder fails: an error, and the pages stay for another try
    std::fs::write(dir.join("lokal-blocker"), b"x").unwrap();
    let mut p = active(&core);
    p.set_targets(vec![
        SaveTarget::folder(dir.join("nas")),
        SaveTarget::folder(dir.join("lokal-blocker")),
    ]);
    core.save_profile(p).unwrap();
    let e = core.save_pdf(&order, Some("Nochmal")).await.unwrap_err();
    assert!(e.contains(&dir.join("nas").display().to_string()), "{e}");
    assert!(e.contains("lokal-blocker"), "{e}");
    assert_eq!(core.held_pages(), 2);
    assert_eq!(core.recent().len(), 1, "nothing new in the list");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn jpeg_pages_and_split_documents_go_to_every_folder() {
    let (core, h, dir) = setup("jpeg-split", &["nas", "lokal"]).await;
    // JPEG: one file per page, the same names in both folders
    let mut p = active(&core);
    p.format = Format::Jpeg;
    core.save_profile(p).unwrap();
    let order = scan(&core, &h, 1).await;
    let saved = core.save_pdf(&order, None).await.unwrap();
    assert_eq!(saved.copies.len(), 2, "both pages copied");
    let jpegs = names(&dir.join("nas"));
    assert_eq!(jpegs.len(), 2, "{jpegs:?}");
    assert!(jpegs.iter().all(|n| n.ends_with(".jpg")));
    assert_eq!(names(&dir.join("lokal")), jpegs);
    let recent = core.recent();
    assert_eq!(recent[0].entry.files.len(), 2);
    assert_eq!(recent[0].entry.copies.len(), 2);
    // PDF split after every sheet: each document in both folders
    let mut p = active(&core);
    p.format = Format::Pdf;
    p.split = Split::Sheet;
    core.save_profile(p).unwrap();
    let order = scan(&core, &h, 2).await;
    let saved = core.save_parts(&order, None).await.unwrap();
    assert!(saved.error.is_none(), "{:?}", saved.error);
    assert_eq!(saved.parts.len(), 2);
    for part in &saved.parts {
        assert_eq!(part.copies.len(), 1);
        assert_eq!(
            part.copies[0].file_name(),
            part.path.as_ref().unwrap().file_name()
        );
    }
    let pdfs = |d: &str| -> Vec<String> {
        names(&dir.join(d))
            .into_iter()
            .filter(|n| n.ends_with(".pdf"))
            .collect()
    };
    assert_eq!(pdfs("nas").len(), 2);
    assert_eq!(pdfs("nas"), pdfs("lokal"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn targets_ticked_after_the_scan_are_used_and_remembered() {
    let (core, h, dir) = setup("ask", &["nas"]).await;
    let mut p = active(&core);
    p.ask_targets = true;
    core.save_profile(p).unwrap();
    let mut s = core.settings();
    s.favorite_folders = vec![dir.join("archiv"), dir.join("steuer")];
    core.set_settings(s).unwrap();
    // offered: the profile's own folder ticked, the extra folders not
    let p = active(&core);
    let offer = core.target_choices(&p);
    let shown: Vec<(&str, bool, bool)> = offer
        .iter()
        .map(|c| (c.name.as_str(), c.on, c.own))
        .collect();
    assert_eq!(
        shown,
        [
            ("nas", true, true),
            ("archiv", false, false),
            ("steuer", false, false)
        ]
    );
    assert_eq!(offer[1].path, dir.join("archiv").display().to_string());
    // the window ticks the archive and a folder chosen there, not the profile's own
    let chosen = vec![
        SaveTarget::folder(dir.join("archiv")),
        SaveTarget::folder(dir.join("anderswo")),
    ];
    let order = scan(&core, &h, 1).await;
    let saved = core
        .save_parts_to(&order, Some("Steuerbescheid"), &p, &chosen)
        .await
        .unwrap();
    assert_eq!(
        saved.parts[0].path,
        Some(dir.join("archiv").join("Steuerbescheid.pdf"))
    );
    assert_eq!(
        saved.parts[0].copies,
        vec![dir.join("anderswo").join("Steuerbescheid.pdf")]
    );
    assert!(names(&dir.join("nas")).is_empty(), "not ticked");
    // the profile itself stays as it was, the choice is remembered
    let p = active(&core);
    assert_eq!(p.targets, vec![SaveTarget::folder(dir.join("nas"))]);
    assert_eq!(p.last_targets, chosen);
    let offer = core.target_choices(&p);
    let shown: Vec<(&str, bool)> = offer.iter().map(|c| (c.name.as_str(), c.on)).collect();
    assert_eq!(
        shown,
        [
            ("nas", false),
            ("archiv", true),
            ("steuer", false),
            ("anderswo", true)
        ]
    );
    // …also after a restart, and saving the profile in the editor keeps it
    assert_eq!(Settings::load(&dir).active().unwrap().last_targets, chosen);
    let mut edited = active(&core);
    edited.last_targets = Vec::new();
    edited.name = "Post".into();
    core.save_profile(edited).unwrap();
    assert_eq!(active(&core).last_targets, chosen);
    // nothing ticked: refused, the pages stay
    let order = scan(&core, &h, 1).await;
    let e = core.save_parts_to(&order, None, &p, &[]).await.unwrap_err();
    assert!(e.contains("mindestens ein Ziel"), "{e}");
    assert_eq!(core.held_pages(), 4);
    // a profile that does not ask saves into its own targets; the automatic one asks nothing
    let mut plain = active(&core);
    plain.ask_targets = false;
    core.save_profile(plain).unwrap();
    let saved = core.save_pdf(&order, Some("Ohne Frage")).await.unwrap();
    assert_eq!(saved.path, Some(dir.join("nas").join("Ohne Frage.pdf")));
    let auto = core
        .settings()
        .profiles
        .into_iter()
        .find(|p| p.automatic)
        .unwrap();
    assert!(core.target_choices(&auto).is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn paperless_is_offered_only_to_pdf_profiles_with_an_address() {
    let (core, _h, dir) = setup("offer-paperless", &["nas"]).await;
    let mut p = active(&core);
    p.ask_targets = true;
    assert!(
        core.target_choices(&p)
            .iter()
            .all(|c| c.target != SaveTarget::Paperless)
    );
    p.paperless_url = "https://paperless.example".into();
    let offer = core.target_choices(&p);
    let last = offer.last().unwrap();
    assert_eq!(last.target, SaveTarget::Paperless);
    assert!(!last.on && !last.own && last.path.is_empty());
    p.format = Format::Jpeg;
    assert!(
        core.target_choices(&p)
            .iter()
            .all(|c| c.target != SaveTarget::Paperless)
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn settings_of_an_older_version_are_taken_over_without_changing_where_scans_go() {
    set_language(Lang::De);
    let dir = temp("older");
    let out = dir.join("out");
    std::fs::write(dir.join("identity.json"), IDENTITY).unwrap();
    // an older version writes the active profile's values beside it too
    let old = serde_json::json!({
        "folder": out, "name_pattern": "Brief {nr}", "ocr": false, "crop": false,
        "auto_rotate": false, "profile": "p1",
        "profiles": [{"id": "p1", "name": "Briefe", "folder": out, "name_pattern": "Brief {nr}",
                      "ocr": false, "crop": false, "auto_rotate": false}]
    });
    std::fs::write(dir.join("settings.json"), old.to_string()).unwrap();
    let (ep, h) = FakeScanner::start().await;
    let core = Core::with_endpoint(AppDirs { base: dir.clone() }, ep);
    let p = active(&core);
    assert_eq!(p.targets, vec![SaveTarget::folder(&out)]);
    assert!(!p.ask_targets);
    let order = scan(&core, &h, 1).await;
    let saved = core.save_pdf(&order, None).await.unwrap();
    assert_eq!(saved.path, Some(out.join("Brief 1.pdf")));
    assert!(saved.copies.is_empty());
    // stored now with the targets, and with the folder an older version reads
    let v: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("settings.json")).unwrap()).unwrap();
    assert_eq!(v["profiles"][0]["folder"], serde_json::json!(out));
    assert_eq!(v["profiles"][0]["targets"][0]["kind"], "folder");
    assert_eq!(v["folder"], serde_json::json!(out));
    let _ = std::fs::remove_dir_all(&dir);
}
