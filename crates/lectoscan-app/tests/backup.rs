use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};

use lectoscan_app::backup::IdentityPlan;
use lectoscan_app::core::{AppDirs, Core};
use lectoscan_app::settings::{AfterButton, AirScan, Appearance, Settings};
use lectoscan_net::Identity;

const IDENTITY: &str = r#"{
  "host_id": "1122334455667788",
  "host_mac": "020000000001",
  "host_port": 55265,
  "json_calls": [
    {"sub": "0x0410", "request": {"current_user_id": "user-1"}},
    {"sub": "0x0610", "request": {"prof_id": "prof-1"}}
  ]
}"#;

/// Another PC's identity (paired on its own).
const OTHER: &str = r#"{
  "host_id": "99aabbccddeeff00",
  "host_mac": "020000000002",
  "host_port": 55265,
  "json_calls": [
    {"sub": "0x0410", "request": {"current_user_id": "user-2"}},
    {"sub": "0x0610", "request": {"prof_id": "prof-2"}}
  ]
}"#;

fn temp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("lectoscan-backup-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A core with its app folder in `dir/app`, optionally with an identity.
fn core_in(dir: &Path, identity: Option<&str>) -> Core {
    let base = dir.join("app");
    std::fs::create_dir_all(&base).unwrap();
    if let Some(id) = identity {
        std::fs::write(base.join("identity.json"), id).unwrap();
    }
    Core::new(AppDirs { base })
}

/// Settings unlike the defaults, with a folder that exists.
fn custom(dir: &Path) -> Settings {
    let folder = dir.join("Scans");
    std::fs::create_dir_all(&folder).unwrap();
    Settings {
        folder,
        name_pattern: "{datum} Brief {nr}".into(),
        after_button: AfterButton::SaveDirectly,
        autostart: false,
        dpi: 600,
        color: false,
        duplex: false,
        crop: false,
        auto_rotate: false,
        ocr: false,
        drop_blank: false,
        appearance: Appearance::Warm,
        // fields added later keep their defaults
        ..Settings::default()
    }
}

/// The settings without the profiles (whose ids differ per PC).
fn flat(s: &Settings) -> Settings {
    Settings {
        profiles: Vec::new(),
        profile: String::new(),
        ..s.clone()
    }
}

fn identity_of(core_dir: &Path) -> Identity {
    Identity::load(core_dir.join("app").join("identity.json")).unwrap()
}

#[test]
fn backup_moves_identity_settings_and_address_to_a_new_pc() {
    let old_dir = temp("move-old");
    let old = core_in(&old_dir, Some(IDENTITY));
    old.set_settings(custom(&old_dir)).unwrap();
    let mut profile = old.settings().active().unwrap().clone();
    profile.email_to = "mail@example.org".into();
    old.save_profile(profile).unwrap();
    old.set_scanner_ip(Ipv4Addr::new(192, 0, 2, 7)).unwrap();
    let file = old_dir.join("lectoscan-sicherung.json");
    old.export_backup(&file).unwrap();

    let v: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(v["format"], "lectoscan-sicherung");
    assert_eq!(v["version"], 1);
    assert_eq!(v["settings"]["dpi"], 600);
    assert_eq!(v["settings"]["color"], false);
    assert_eq!(v["settings"]["drop_blank"], false);
    assert_eq!(v["settings"]["appearance"], "warm");
    assert_eq!(v["scanner"]["ip"], "192.0.2.7");
    assert_eq!(v["identity"]["host_id"], "1122334455667788");

    let new_dir = temp("move-new");
    let new = core_in(&new_dir, None);
    let info = new.read_backup(&file).unwrap();
    assert_eq!(info.kind, "sicherung");
    assert_eq!(info.identity, IdentityPlan::Take);
    // the backup carries the profiles too
    assert_eq!(info.settings.as_ref(), Some(&old.settings()));
    assert_eq!(info.settings.as_ref().map(flat), Some(custom(&old_dir)));
    assert!(info.settings_differ);
    assert!(!info.folder_missing);
    assert!(info.scanner);

    let done = new.import_backup(&file, true).unwrap();
    assert_eq!(done.identity, IdentityPlan::Take);
    assert!(done.settings_replaced);
    assert!(done.scanner_set);
    assert!(new.has_identity());
    assert_eq!(identity_of(&new_dir), identity_of(&old_dir));
    assert_eq!(new.settings(), old.settings());
    assert_eq!(new.scanner_ip(), Some(Ipv4Addr::new(192, 0, 2, 7)));
    // also after a restart
    let again = Core::new(AppDirs {
        base: new_dir.join("app"),
    });
    assert_eq!(again.settings(), old.settings());
    let _ = std::fs::remove_dir_all(&old_dir);
    let _ = std::fs::remove_dir_all(&new_dir);
}

#[test]
fn airscan_stays_off_after_a_backup_is_imported() {
    // it has no password: only the user switches it on, on each computer
    let old_dir = temp("airscan-old");
    let old = core_in(&old_dir, Some(IDENTITY));
    let mut s = custom(&old_dir);
    s.airscan = AirScan {
        on: true,
        port: 8090,
    };
    old.set_settings(s).unwrap();
    let file = old_dir.join("lectoscan-sicherung.json");
    old.export_backup(&file).unwrap();

    let new_dir = temp("airscan-new");
    let new = core_in(&new_dir, None);
    assert!(new.import_backup(&file, true).unwrap().settings_replaced);
    let off = AirScan {
        on: false,
        port: 8090,
    };
    assert_eq!(new.settings().airscan, off);
    assert_eq!(new.settings().dpi, 600);
    // nothing left to take over, then
    assert!(!new.read_backup(&file).unwrap().settings_differ);
    // also on the computer it was on
    old.import_backup(&file, true).unwrap();
    assert_eq!(old.settings().airscan, off);
    let _ = std::fs::remove_dir_all(&old_dir);
    let _ = std::fs::remove_dir_all(&new_dir);
}

#[test]
fn an_existing_identity_is_never_replaced() {
    let dir = temp("keep");
    let old = core_in(&dir.join("old"), Some(IDENTITY));
    old.set_settings(custom(&dir)).unwrap();
    let file = dir.join("sicherung.json");
    old.export_backup(&file).unwrap();

    let other_dir = dir.join("other");
    let other = core_in(&other_dir, Some(OTHER));
    let before = std::fs::read_to_string(other_dir.join("app").join("identity.json")).unwrap();
    assert_eq!(
        other.read_backup(&file).unwrap().identity,
        IdentityPlan::Kept
    );
    let done = other.import_backup(&file, true).unwrap();
    assert_eq!(done.identity, IdentityPlan::Kept);
    assert!(done.settings_replaced, "settings may still be taken over");
    assert_eq!(
        std::fs::read_to_string(other_dir.join("app").join("identity.json")).unwrap(),
        before,
        "identity untouched"
    );

    let same_dir = dir.join("same");
    let same = core_in(&same_dir, Some(IDENTITY));
    assert_eq!(
        same.read_backup(&file).unwrap().identity,
        IdentityPlan::Same
    );
    assert_eq!(
        same.import_backup(&file, false).unwrap().identity,
        IdentityPlan::Same
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn replacement_is_offered_only_for_two_different_valid_identities_in_a_backup() {
    let dir = temp("offer");
    let file = dir.join("backup.json");
    let old = core_in(&dir.join("old"), Some(IDENTITY));
    old.export_backup(&file).unwrap();
    let offered = |core: &Core, path: &Path| {
        let info = serde_json::to_value(core.read_backup(path).unwrap()).unwrap();
        info["can_replace_identity"] == true
    };
    let current = core_in(&dir, Some(OTHER));
    assert!(offered(&current, &file));
    assert!(!offered(&old, &file));
    assert!(!offered(&current, &dir.join("old/app/identity.json")));
    assert!(!offered(&core_in(&dir.join("broken"), Some("{")), &file));
    let empty = core_in(&dir.join("empty"), None);
    assert!(!offered(&empty, &file));
    empty.export_backup(&file).unwrap();
    assert!(!offered(&current, &file));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn settings_are_only_replaced_when_confirmed() {
    let dir = temp("confirm");
    let old = core_in(&dir.join("old"), Some(IDENTITY));
    old.set_settings(custom(&dir)).unwrap();
    old.set_scanner_ip(Ipv4Addr::new(192, 0, 2, 7)).unwrap();
    let file = dir.join("sicherung.json");
    old.export_backup(&file).unwrap();

    let new = core_in(&dir.join("new"), None);
    let mine = Settings {
        dpi: 150,
        ..custom(&dir)
    };
    new.set_settings(mine.clone()).unwrap();
    new.set_scanner_ip(Ipv4Addr::new(192, 0, 2, 9)).unwrap();
    let done = new.import_backup(&file, false).unwrap();
    assert_eq!(done.identity, IdentityPlan::Take);
    assert!(!done.settings_replaced);
    assert!(
        !done.scanner_set,
        "a remembered address stays without confirmation"
    );
    assert_eq!(flat(&new.settings()), mine);
    assert_eq!(new.scanner_ip(), Some(Ipv4Addr::new(192, 0, 2, 9)));

    // without a remembered address the backup's one is taken anyway
    let fresh = core_in(&dir.join("fresh"), None);
    let done = fresh.import_backup(&file, false).unwrap();
    assert!(done.scanner_set);
    assert_eq!(fresh.scanner_ip(), Some(Ipv4Addr::new(192, 0, 2, 7)));
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn replacing_identity_keeps_the_original_and_reopens_the_fake_session() {
    use lectoscan_app::core::Connection;
    use lectoscan_net::fake::FakeScanner;

    let dir = temp("replace");
    let base = dir.join("app");
    std::fs::create_dir_all(&base).unwrap();
    let original = format!("{IDENTITY}\n\n");
    std::fs::write(base.join("identity.json"), &original).unwrap();
    std::fs::write(base.join("identity-old.json"), "earlier").unwrap();
    let (ep, fake) = FakeScanner::start().await;
    let core = Core::with_endpoint(AppDirs { base: base.clone() }, ep);
    let mut settings = core.settings();
    assert_eq!(core.connect().await, Connection::Connected);
    fake.not_selected();

    let old = core_in(&dir.join("old"), Some(OTHER));
    let file = dir.join("backup.json");
    old.export_backup(&file).unwrap();
    assert!(core.read_backup(&file).unwrap().can_replace_identity);
    let done = core
        .import_backup_replacing_identity(&file, false)
        .await
        .unwrap();
    assert_eq!(done.identity, IdentityPlan::Replaced);
    assert!(!done.settings_replaced && !done.scanner_set);
    // Keep every setting, with the same derived panel IDs as after a restart.
    lectoscan_app::panel::assign_ids(
        &mut settings.profiles,
        &identity_of(&dir.join("old")).prof_id,
    );
    assert_eq!(
        core.settings().profiles[0].panel_id,
        settings.profiles[0].panel_id
    );
    assert_eq!(core.settings(), settings);
    assert_eq!(identity_of(&dir), identity_of(&dir.join("old")));
    assert_eq!(
        std::fs::read_to_string(base.join("identity-old.json")).unwrap(),
        "earlier"
    );
    assert_eq!(
        std::fs::read_to_string(base.join("identity-old-2.json")).unwrap(),
        original
    );
    assert_eq!(core.connect().await, Connection::NotSelected);
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn a_later_write_error_reports_the_identity_change() {
    let dir = temp("partial-write");
    let core = core_in(&dir, Some(IDENTITY));
    let old = core_in(&dir.join("old"), Some(OTHER));
    let file = dir.join("backup.json");
    old.set_scanner_ip(Ipv4Addr::new(192, 0, 2, 7)).unwrap();
    old.export_backup(&file).unwrap();
    assert!(core.read_backup(&file).unwrap().can_replace_identity);
    std::fs::create_dir(dir.join("app/scanner.json")).unwrap();
    let error = core
        .import_backup_replacing_identity(&file, false)
        .await
        .unwrap_err();
    assert!(error.contains(&lectoscan_app::i18n::t("restore.done_id_replaced")));
    assert_eq!(
        std::fs::read_to_string(dir.join("app/identity-old.json")).unwrap(),
        IDENTITY
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn replacing_identity_refuses_stale_confirmation_and_keeps_files_on_error() {
    let dir = temp("stale");
    let core = core_in(&dir, Some(IDENTITY));
    let old = core_in(&dir.join("old"), Some(OTHER));
    let file = dir.join("backup.json");
    old.export_backup(&file).unwrap();
    let base = dir.join("app");
    let path = base.join("identity.json");
    let settings = core.settings();
    assert!(
        core.import_backup_replacing_identity(&file, true)
            .await
            .is_err()
    );
    assert!(core.read_backup(&file).unwrap().can_replace_identity);
    let changed = OTHER.replace("user-2", "user-3");
    std::fs::write(&path, &changed).unwrap();
    assert!(
        core.import_backup_replacing_identity(&file, true)
            .await
            .is_err()
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), changed);
    assert!(core.read_backup(&file).unwrap().can_replace_identity);
    std::fs::write(&file, OTHER).unwrap();
    assert!(
        core.import_backup_replacing_identity(&file, true)
            .await
            .is_err()
    );
    old.export_backup(&file).unwrap();
    assert!(core.read_backup(&file).unwrap().can_replace_identity);
    let tmp = base.join("identity.json.tmp");
    std::fs::write(&tmp, "busy").unwrap();
    assert!(
        core.import_backup_replacing_identity(&file, true)
            .await
            .is_err()
    );
    assert_eq!(std::fs::read_to_string(tmp).unwrap(), "busy");
    assert_eq!(std::fs::read_to_string(path).unwrap(), changed);
    assert_eq!(core.settings(), settings);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_plain_identity_file_still_imports_once() {
    let dir = temp("plain");
    let src = dir.join("lectoscan-kennung.json");
    std::fs::write(&src, IDENTITY).unwrap();
    let core = core_in(&dir, None);
    let info = core.read_backup(&src).unwrap();
    assert_eq!(info.kind, "kennung");
    assert_eq!(info.identity, IdentityPlan::Take);
    assert_eq!(info.settings, None);
    assert!(!info.scanner);
    let settings_before = core.settings();
    let done = core.import_backup(&src, true).unwrap();
    assert_eq!(done.identity, IdentityPlan::Take);
    assert!(!done.settings_replaced);
    assert!(core.has_identity());
    assert_eq!(identity_of(&dir), Identity::load(&src).unwrap());
    assert_eq!(core.settings(), settings_before);
    assert!(
        core.import_backup(&src, true).is_err(),
        "a lone identity never replaces one"
    );

    let broken = dir.join("broken.json");
    std::fs::write(&broken, "{").unwrap();
    let other = core_in(&dir.join("other"), None);
    assert!(other.read_backup(&broken).is_err());
    assert!(other.import_backup(&broken, true).is_err());
    assert!(!other.has_identity());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn foreign_newer_or_broken_backups_change_nothing() {
    let dir = temp("refuse");
    let core = core_in(&dir, None);
    let write = |name: &str, v: serde_json::Value| {
        let p = dir.join(name);
        std::fs::write(&p, v.to_string()).unwrap();
        p
    };
    let id: serde_json::Value = serde_json::from_str(IDENTITY).unwrap();

    let newer = write(
        "newer.json",
        serde_json::json!({"format": "lectoscan-sicherung", "version": 2, "identity": id}),
    );
    let e = core.read_backup(&newer).unwrap_err();
    assert!(e.contains("neueren"), "{e}");
    assert!(core.import_backup(&newer, true).is_err());

    let foreign = write("foreign.json", serde_json::json!({"profiles": []}));
    assert!(core.read_backup(&foreign).is_err());

    // a bad resolution is refused before the identity is written
    let bad = write(
        "bad.json",
        serde_json::json!({"format": "lectoscan-sicherung", "version": 1, "identity": id,
            "settings": {"dpi": 250}}),
    );
    assert!(core.import_backup(&bad, true).is_err());
    assert!(!core.has_identity());

    let bad_id = write(
        "bad-id.json",
        serde_json::json!({"format": "lectoscan-sicherung", "version": 1,
            "identity": {"host_id": "11"}}),
    );
    assert!(core.read_backup(&bad_id).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn partial_backups_keep_defaults_and_report_a_missing_folder() {
    let dir = temp("partial");
    let core = core_in(&dir, Some(IDENTITY));
    let p = dir.join("teil.json");
    let gone = dir.join("gibt-es-nicht");
    std::fs::write(
        &p,
        serde_json::json!({"format": "lectoscan-sicherung", "version": 1,
            "settings": {"folder": gone, "dpi": 150, "neu": true}})
        .to_string(),
    )
    .unwrap();
    let info = core.read_backup(&p).unwrap();
    assert_eq!(info.identity, IdentityPlan::None);
    let s = info.settings.unwrap();
    assert_eq!((s.dpi, s.folder.clone()), (150, gone));
    assert_eq!(s.name_pattern, Settings::default().name_pattern);
    assert!(info.folder_missing);
    assert!(info.settings_differ);
    core.import_backup(&p, true).unwrap();
    assert_eq!(core.settings().dpi, 150);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn export_works_without_identity_and_never_into_the_app_folder() {
    let dir = temp("export");
    let core = core_in(&dir, None);
    let file = dir.join("nur-einstellungen.json");
    core.export_backup(&file).unwrap();
    let v: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert!(v["identity"].is_null());
    assert!(v["settings"].is_object());

    std::fs::write(dir.join("app").join("identity.json"), IDENTITY).unwrap();
    let inside = dir.join("app").join("identity.json");
    assert!(core.export_backup(&inside).is_err());
    assert_eq!(std::fs::read_to_string(&inside).unwrap(), IDENTITY);
    // overwriting an older backup (the save dialog asked) is fine
    core.export_backup(&file).unwrap();
    let v: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(v["identity"]["host_id"], "1122334455667788");
    let _ = std::fs::remove_dir_all(&dir);
}
