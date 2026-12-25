//! The app's profiles on the scanner's touch panel, against the fake scanner: stable panel IDs,
//! writing them when they change, and the button scan following the panel's choice.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use lectoscan_app::core::{AppDirs, Connection, Core, PanelSync};
use lectoscan_app::i18n::t;
use lectoscan_app::profiles::Profile;
use lectoscan_app::settings::Settings;
use lectoscan_net::Trigger;
use lectoscan_net::fake::{FakeHandle, FakeScanner};
use serde_json::{Value, json};

const IDENTITY: &str = r#"{
  "host_id": "1122334455667788",
  "host_mac": "020000000001",
  "host_port": 55265,
  "json_calls": [
    {"sub": "0x0410", "request": {"current_user_id": "user-1"}},
    {"sub": "0x0610", "request": {"prof_id": "prof-1"}}
  ]
}"#;
/// Host ID and profile ID of `IDENTITY`.
const OWN_HOST: &str = "1122334455667788";
const OWN_PROF: &str = "prof-1";
const DELAY: Duration = Duration::from_millis(300);

fn temp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("lectoscan-panel-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// Settings that fix the language (profile names) and keep the scans fast.
fn settings_file(dir: &std::path::Path) {
    std::fs::write(
        dir.join("settings.json"),
        r#"{"language": "de", "crop": false, "auto_rotate": false}"#,
    )
    .unwrap();
}

fn core_in(dir: &std::path::Path, ep: lectoscan_net::Endpoint) -> Arc<Core> {
    Arc::new(
        Core::with_endpoint(
            AppDirs {
                base: dir.to_path_buf(),
            },
            ep,
        )
        .with_panel_delay(DELAY),
    )
}

/// A paired core and a fake scanner whose panel has `selected` picked; the list holds a profile
/// of another user and Lectoscan's single profile from pairing.
async fn setup(name: &str, selected: &str) -> (Arc<Core>, FakeHandle, PathBuf) {
    let dir = temp(name);
    std::fs::write(dir.join("identity.json"), IDENTITY).unwrap();
    settings_file(&dir);
    let (ep, h) = FakeScanner::start().await;
    h.initial_list(
        json!({"conn_user": {"select": {"id": selected, "kind": 1}, "users": [
            {"app_ver": 1, "host_id": "aaaaaaaaaaaaaaaa", "name": "PC-A"},
            {"app_ver": 1, "host_id": OWN_HOST, "name": "Lectoscan"}]},
        "profiles": [foreign(), own_single()], "version": 3}),
    );
    let core = core_in(&dir, ep);
    (core, h, dir)
}

fn foreign() -> Value {
    json!({"prof_id": "p1", "prof_name": "Fremd", "user_id": "ua", "disp_order": 1,
        "scan_info": [{"color_mode": "auto", "resolution": "auto"}]})
}

fn own_single() -> Value {
    json!({"prof_id": OWN_PROF, "prof_name": "Lectoscan", "user_id": "user-1", "disp_order": 2,
        "scan_info": [{"color_mode": "color", "resolution": "superfine", "paper_handling": "both"}]})
}

fn writes(h: &FakeHandle) -> usize {
    h.control_cmds()
        .iter()
        .filter(|c| **c == (0x41, Some(0x0110)))
        .count()
}

/// Lectoscan's profiles on the fake panel: (prof_id, name) in panel order.
fn panel(h: &FakeHandle) -> Vec<(String, String)> {
    let list = h.list();
    let mut own: Vec<&Value> = list["profiles"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|p| p["user_id"] == "user-1")
        .collect();
    own.sort_by_key(|p| p["disp_order"].as_i64().unwrap_or(0));
    own.iter()
        .map(|p| {
            (
                p["prof_id"].as_str().unwrap().to_owned(),
                p["prof_name"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

fn app_panel(s: &Settings) -> Vec<(String, String)> {
    s.profiles
        .iter()
        .map(|p| (p.panel_id.clone(), p.name.clone()))
        .collect()
}

fn backups(dir: &std::path::Path) -> usize {
    std::fs::read_dir(dir.join("backups")).map_or(0, |d| d.count())
}

#[tokio::test]
async fn panel_ids_are_given_once_and_survive_reorder_rename_and_restart() {
    let (core, _h, dir) = setup("ids", OWN_HOST).await;
    let s = core.settings();
    // the four former quick choices and the automatic profile
    assert_eq!(s.profiles.len(), 5);
    assert_eq!(
        s.profiles[0].panel_id, OWN_PROF,
        "the first keeps the identity's"
    );
    for p in &s.profiles[1..] {
        assert_eq!(p.panel_id, lectoscan_net::panel_prof_id(OWN_PROF, &p.id));
    }
    let ids: Vec<(String, String)> = s
        .profiles
        .iter()
        .map(|p| (p.id.clone(), p.panel_id.clone()))
        .collect();
    // move the first down, rename the third, edit through the window without a panel ID
    core.move_profile(&s.profiles[0].id, false).unwrap();
    let mut third = core.settings().profiles[2].clone();
    third.name = "Umbenannt".into();
    third.panel_id.clear();
    core.save_profile(third).unwrap();
    let mut whole = core.settings();
    for p in &mut whole.profiles {
        p.panel_id.clear();
    }
    core.set_settings(whole).unwrap();
    let check = |s: &Settings| {
        for (id, panel_id) in &ids {
            let p = s.profiles.iter().find(|p| p.id == *id).unwrap();
            assert_eq!(p.panel_id, *panel_id, "{}", p.name);
        }
    };
    check(&core.settings());
    // kept in the settings file
    let (ep, _h2) = FakeScanner::start().await;
    check(&core_in(&dir, ep).settings());
    // a copy of a profile (new id, the original's panel ID sent along) gets its own
    let copy = Profile {
        id: String::new(),
        name: "Kopie".into(),
        ..core.settings().profiles[1].clone()
    };
    let s = core.save_profile(copy).unwrap();
    let new = s.profiles.last().unwrap();
    assert_eq!(
        new.panel_id,
        lectoscan_net::panel_prof_id(OWN_PROF, &new.id)
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn connect_brings_the_panel_in_line_once_and_keeps_others_profiles() {
    let (core, h, dir) = setup("connect", OWN_HOST).await;
    assert_eq!(core.connect().await, Connection::Connected);
    assert_eq!(writes(&h), 0, "connecting itself never writes");
    assert_eq!(core.sync_panel().await, PanelSync::Written);
    assert_eq!(writes(&h), 1);
    assert_eq!(backups(&dir), 1, "user list backed up first");
    assert_eq!(panel(&h), app_panel(&core.settings()));
    assert_eq!(
        h.list()["profiles"][0],
        foreign(),
        "others' profile unchanged"
    );
    // the session was closed for writing; the new one finds the panel in line
    assert_eq!(core.connect().await, Connection::Connected);
    assert_eq!(core.sync_panel().await, PanelSync::InSync);
    assert_eq!(core.sync_panel().await, PanelSync::Idle);
    assert_eq!(writes(&h), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn several_quick_edits_are_written_once() {
    let (core, h, dir) = setup("edits", OWN_HOST).await;
    core.connect().await;
    assert_eq!(core.sync_panel().await, PanelSync::Written);
    core.connect().await;
    assert_eq!(core.sync_panel().await, PanelSync::InSync);

    let s = core.settings();
    core.move_profile(&s.profiles[3].id, true).unwrap();
    let mut p = core.settings().profiles[0].clone();
    p.name = "Briefe".into();
    p.dpi = 600;
    core.save_profile(p).unwrap();
    core.delete_profile(&core.settings().profiles[1].id)
        .unwrap();
    assert_eq!(core.sync_panel().await, PanelSync::Waiting);
    assert_eq!(writes(&h), 1, "not while edits come in");
    tokio::time::sleep(DELAY + Duration::from_millis(100)).await;
    assert_eq!(core.sync_panel().await, PanelSync::Written);
    assert_eq!(writes(&h), 2);
    assert_eq!(panel(&h), app_panel(&core.settings()));
    assert_eq!(panel(&h)[0].1, "Briefe");
    let shown = h.list()["profiles"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["prof_name"] == "Briefe")
        .unwrap()["scan_info"][0]["resolution"]
        .clone();
    assert_eq!(shown, "excellent");
    // a change that does not reach the panel (another folder) writes nothing
    let mut s = core.settings();
    s.folder = dir.join("woanders");
    core.set_settings(s).unwrap();
    tokio::time::sleep(DELAY + Duration::from_millis(100)).await;
    assert_eq!(core.sync_panel().await, PanelSync::Idle);
    assert_eq!(writes(&h), 2);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The icons of Lectoscan's profiles on the fake panel, in panel order.
fn panel_icons(h: &FakeHandle) -> Vec<u64> {
    let list = h.list();
    let mut own: Vec<&Value> = list["profiles"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|p| p["user_id"] == "user-1")
        .collect();
    own.sort_by_key(|p| p["disp_order"].as_i64().unwrap_or(0));
    own.iter().map(|p| p["icon_id"].as_u64().unwrap()).collect()
}

#[tokio::test]
async fn the_panel_shows_each_profiles_icon_and_a_new_icon_is_written() {
    let (core, h, dir) = setup("icons", OWN_HOST).await;
    core.connect().await;
    assert_eq!(core.sync_panel().await, PanelSync::Written);
    // document, grey, photo, front side only, automatic
    assert_eq!(panel_icons(&h), [7, 7, 12, 7, 7]);
    core.connect().await;
    assert_eq!(core.sync_panel().await, PanelSync::InSync);

    // only the icon changes: that alone is written
    let mut p = core.settings().profiles[1].clone();
    p.panel_icon = 24;
    core.save_profile(p).unwrap();
    tokio::time::sleep(DELAY + Duration::from_millis(100)).await;
    assert_eq!(core.sync_panel().await, PanelSync::Written);
    assert_eq!(writes(&h), 2);
    assert_eq!(panel_icons(&h), [7, 24, 12, 7, 7]);
    // the colour of the icons stays as Lectoscan always wrote it
    let own = h.list()["profiles"].clone();
    assert!(
        own.as_array()
            .unwrap()
            .iter()
            .filter(|p| p["user_id"] == "user-1")
            .all(|p| p["color_id"] == 2)
    );
    // the panel now matches, also after connecting again
    core.connect().await;
    assert_eq!(core.sync_panel().await, PanelSync::InSync);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn an_icon_number_outside_1_to_30_is_refused() {
    let (core, _h, dir) = setup("icon-range", OWN_HOST).await;
    let before = core.settings();
    for icon in [0, 31, 99] {
        let mut p = before.profiles[0].clone();
        p.panel_icon = icon;
        assert!(core.save_profile(p).is_err(), "icon {icon}");
    }
    assert_eq!(core.settings(), before);
    let mut p = before.profiles[0].clone();
    p.panel_icon = 30;
    assert_eq!(core.save_profile(p).unwrap().profiles[0].panel_icon, 30);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn nothing_is_written_while_another_user_is_selected() {
    let (core, h, dir) = setup("other", "aaaaaaaaaaaaaaaa").await;
    let before = h.list();
    assert_eq!(core.connect().await, Connection::Connected);
    assert_eq!(core.sync_panel().await, PanelSync::NotSelected);
    let mut p = core.settings().profiles[0].clone();
    p.name = "Neu".into();
    core.save_profile(p).unwrap();
    tokio::time::sleep(DELAY + Duration::from_millis(100)).await;
    assert_eq!(core.sync_panel().await, PanelSync::NotSelected);
    assert_eq!(writes(&h), 0);
    assert_eq!(h.list(), before);
    assert_eq!(backups(&dir), 0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn switched_off_only_the_single_profile_is_written() {
    let (core, h, dir) = setup("off", OWN_HOST).await;
    core.connect().await;
    assert_eq!(core.sync_panel().await, PanelSync::Written);
    assert_eq!(panel(&h).len(), 5);
    let mut s = core.settings();
    s.panel_profiles = false;
    core.set_settings(s).unwrap();
    tokio::time::sleep(DELAY + Duration::from_millis(100)).await;
    assert_eq!(core.sync_panel().await, PanelSync::Written);
    assert_eq!(
        panel(&h),
        [(OWN_PROF.to_owned(), "Lectoscan".to_owned())],
        "as before there were several"
    );
    assert_eq!(h.list()["profiles"][0], foreign());
    // the button scan keeps the active profile, the panel is not asked
    h.select_profile(OWN_PROF);
    let active = core
        .select_profile(&core.settings().profiles[2].id)
        .unwrap();
    core.connect().await;
    let r = core.scan(Trigger::Button).await;
    assert_eq!(r.profile, active.profile);
    assert!(!h.control_cmds().contains(&(0x41, Some(0x0200))));
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn pairing_again_writes_all_profiles() {
    let (core, h, dir) = setup("repair", OWN_HOST).await;
    let r = core.pair().await.unwrap();
    assert!(r.profile_written);
    assert_eq!(panel(&h), app_panel(&core.settings()));
    assert_eq!(h.list()["profiles"][0], foreign());
    // nothing left to do afterwards
    core.connect().await;
    assert_eq!(core.sync_panel().await, PanelSync::InSync);
    assert_eq!(writes(&h), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn the_button_scan_takes_the_profile_chosen_on_the_panel() {
    let (core, h, dir) = setup("button", OWN_HOST).await;
    core.connect().await;
    assert_eq!(core.sync_panel().await, PanelSync::Written);
    let s = core.settings();
    assert_eq!(s.profile, s.profiles[0].id);
    let photo = s.profiles[2].clone();
    h.select_profile(&photo.panel_id);
    core.connect().await;
    let r = core.scan(Trigger::Button).await;
    assert!(r.error.is_none(), "{:?}", r.error);
    assert!(!r.pages.is_empty());
    assert_eq!(r.profile, photo.id, "the pages carry the panel's profile");
    let now = core.settings();
    assert_eq!(now.profile, photo.id, "and it is the active one now");
    assert_eq!(now.dpi, photo.dpi);
    let (bound, gone) = core.bound_profile(&r.profile);
    assert!(!gone);
    assert_eq!(bound.id, photo.id);
    // the panel was asked after the button, not before
    assert!(h.control_cmds().contains(&(0x41, Some(0x0200))));
    // a scan from the PC does not ask the panel
    let asked = |h: &FakeHandle| {
        h.control_cmds()
            .iter()
            .filter(|c| **c == (0x41, Some(0x0200)))
            .count()
    };
    let before = asked(&h);
    let first = now.profiles[0].id.clone();
    core.select_profile(&first).unwrap();
    let r = core.scan(Trigger::Pc).await;
    assert_eq!(r.profile, first);
    assert_eq!(asked(&h), before);
    let log = std::fs::read_to_string(dir.join("logs").join("lectoscan.log")).unwrap();
    assert!(log.contains("panel: scanning with the profile chosen on the panel (profile 3 of 5)"));
    assert!(!log.contains(&photo.panel_id), "no IDs in the log");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn an_unknown_or_unreadable_panel_choice_keeps_the_active_profile() {
    let (core, h, dir) = setup("unknown", OWN_HOST).await;
    core.connect().await;
    assert_eq!(core.sync_panel().await, PanelSync::Written);
    let active = core.settings().profiles[1].id.clone();
    core.select_profile(&active).unwrap();
    // another user's profile
    h.select_profile("p1");
    core.connect().await;
    let r = core.scan(Trigger::Button).await;
    assert!(r.error.is_none(), "{:?}", r.error);
    assert_eq!(r.profile, active);
    assert_eq!(core.settings().profile, active);
    // the scanner cannot tell
    h.reject_selected_profile();
    h.pages(1);
    let r = core.scan(Trigger::Button).await;
    assert!(r.error.is_none(), "{:?}", r.error);
    assert_eq!(r.profile, active);
    let log = std::fs::read_to_string(dir.join("logs").join("lectoscan.log")).unwrap();
    assert!(log.contains("the profile chosen on the panel is not one of Lectoscan's"));
    assert!(log.contains("asking for the chosen profile failed"));
    assert!(log.contains("scanning with the active profile (profile 2 of 5)"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_failed_write_is_not_repeated_until_the_profiles_change() {
    let (core, h, dir) = setup("fail", OWN_HOST).await;
    h.reject_list();
    core.connect().await;
    assert!(matches!(core.sync_panel().await, PanelSync::Failed(_)));
    assert_eq!(writes(&h), 1);
    core.connect().await;
    assert_eq!(core.sync_panel().await, PanelSync::Idle);
    assert_eq!(writes(&h), 1, "the same profiles are not tried again");
    let mut p = core.settings().profiles[0].clone();
    p.name = "Anders".into();
    core.save_profile(p).unwrap();
    tokio::time::sleep(DELAY + Duration::from_millis(100)).await;
    assert!(matches!(core.sync_panel().await, PanelSync::Failed(_)));
    assert_eq!(writes(&h), 2);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The scanner shows this computer with the app's old name: the Scanner card's button writes the
/// new name (backup first), and only then.
#[tokio::test]
async fn the_old_name_on_the_panel_changes_only_on_request() {
    let dir = temp("old-name");
    std::fs::write(dir.join("identity.json"), IDENTITY).unwrap();
    settings_file(&dir);
    let (ep, h) = FakeScanner::start().await;
    let mut single = own_single();
    single["prof_name"] = json!("Onyxscan");
    single["user_name"] = json!("Onyxscan");
    h.initial_list(
        json!({"conn_user": {"select": {"id": OWN_HOST, "kind": 1}, "users": [
            {"app_ver": 1, "host_id": "aaaaaaaaaaaaaaaa", "name": "PC-A"},
            {"app_ver": 1, "host_id": OWN_HOST, "name": "Onyxscan"}]},
        "profiles": [foreign(), single], "version": 3}),
    );
    let core = core_in(&dir, ep);
    assert!(!core.shows_old_name(), "not known before a session");
    assert_eq!(core.connect().await, Connection::Connected);
    assert!(core.shows_old_name());
    // bringing the panel in line keeps the old user name
    let _ = core.sync_panel().await;
    tokio::time::sleep(DELAY * 2).await;
    let _ = core.sync_panel().await;
    assert_eq!(h.list()["conn_user"]["users"][1]["name"], "Onyxscan");
    let before = backups(&dir);

    core.rename_on_panel().await.unwrap();
    assert!(!core.shows_old_name());
    let list = h.list();
    assert_eq!(list["conn_user"]["users"][1]["name"], "Lectoscan");
    assert_eq!(list["conn_user"]["users"][0]["name"], "PC-A");
    assert_eq!(list["profiles"][0], foreign());
    assert!(
        list["profiles"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|p| p["user_id"] == "user-1")
            .all(|p| p["user_name"] == "Lectoscan" && p["prof_name"] != "Onyxscan")
    );
    assert_eq!(backups(&dir), before + 1, "the list is backed up first");
    // a second click writes nothing
    let written = writes(&h);
    assert!(core.rename_on_panel().await.is_err());
    assert_eq!(writes(&h), written);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn profiles_the_scanner_does_not_keep_are_not_written_again_and_again() {
    let (core, h, dir) = setup("forgets", OWN_HOST).await;
    h.forget_profiles();
    core.connect().await;
    assert_eq!(core.sync_panel().await, PanelSync::Written);
    for _ in 0..3 {
        core.connect().await;
        let again = core.sync_panel().await;
        assert_ne!(again, PanelSync::Written);
    }
    assert_eq!(writes(&h), 1);
    assert_eq!(backups(&dir), 1);
    // a changed profile is a new reason to try, once
    let mut p = core.settings().profiles[0].clone();
    p.name = "Neu".into();
    core.save_profile(p).unwrap();
    tokio::time::sleep(DELAY + Duration::from_millis(100)).await;
    assert_eq!(core.sync_panel().await, PanelSync::Written);
    core.connect().await;
    assert_ne!(core.sync_panel().await, PanelSync::Written);
    assert_eq!(writes(&h), 2);
    let _ = std::fs::remove_dir_all(&dir);
}

fn nas_folder() -> lectoscan_app::scanner_folders::ScannerFolder {
    lectoscan_app::scanner_folders::ScannerFolder {
        name: " NAS ".into(),
        address: r"\\192.0.2.10\scans".into(),
        user: "scanner".into(),
        ..Default::default()
    }
}

async fn settle(core: &Core) -> PanelSync {
    tokio::time::sleep(DELAY + Duration::from_millis(50)).await;
    core.sync_panel().await
}

#[tokio::test]
async fn a_network_folder_reaches_the_panel_and_leaves_it_again() {
    let (core, h, dir) = setup("folder", OWN_HOST).await;
    assert_eq!(core.connect().await, Connection::Connected);
    core.sync_panel().await;
    let profiles = panel(&h).len();

    // what is missing is said, nothing stored
    assert!(core.save_scanner_folder(nas_folder(), None).is_err());
    let mut no_address = nas_folder();
    no_address.address = "NAS".into();
    assert!(core.save_scanner_folder(no_address, Some("x")).is_err());
    assert!(core.settings().scanner_folders.is_empty());

    let v = core
        .save_scanner_folder(nas_folder(), Some("top-secret-1"))
        .unwrap();
    assert!(v.supported && v.folders[0].has_password && !v.folders[0].on_panel);
    assert_eq!(settle(&core).await, PanelSync::Written);
    let shown = panel(&h);
    assert_eq!(shown.len(), profiles + 1);
    assert_eq!(shown.last().unwrap().1, "NAS");
    assert!(core.scanner_folders().folders[0].on_panel);
    // the password is in no file of the app
    let settings = std::fs::read_to_string(dir.join("settings.json")).unwrap();
    assert!(settings.contains("192.0.2.10") && !settings.contains("top-secret-1"));

    // what the scanner shows afterwards counts as the same: no second write
    let before = writes(&h);
    assert_eq!(core.connect().await, Connection::Connected);
    assert_eq!(core.sync_panel().await, PanelSync::InSync);
    assert_eq!(writes(&h), before);

    // a new password alone is written too
    let stored = core.settings().scanner_folders[0].clone();
    core.save_scanner_folder(stored.clone(), Some("top-secret-2"))
        .unwrap();
    assert_eq!(settle(&core).await, PanelSync::Written);

    core.delete_scanner_folder(&stored.id).unwrap();
    assert_eq!(settle(&core).await, PanelSync::Written);
    assert_eq!(panel(&h).len(), profiles);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_refused_network_folder_is_named_and_tried_again_when_saved() {
    let (core, h, dir) = setup("folder-refused", OWN_HOST).await;
    assert_eq!(core.connect().await, Connection::Connected);
    core.sync_panel().await;
    let before = panel(&h);
    h.folder_password("something else");
    core.save_scanner_folder(nas_folder(), Some("wrong"))
        .unwrap();
    assert!(matches!(settle(&core).await, PanelSync::Failed(_)));
    let v = core.scanner_folders();
    assert!(v.error.unwrap().contains("01010000"));
    assert!(!v.folders[0].on_panel);
    assert_eq!(panel(&h), before, "the profiles stay");
    let tries = writes(&h);
    assert_eq!(core.connect().await, Connection::Connected);
    core.sync_panel().await;
    assert_eq!(writes(&h), tries, "not again and again");
    core.save_scanner_folder(core.settings().scanner_folders[0].clone(), None)
        .unwrap();
    assert!(core.scanner_folders().error.is_none());
    settle(&core).await;
    assert_eq!(writes(&h), tries + 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_folder_the_scanner_silently_keeps_as_it_was_is_named() {
    // an iX1600 whose folder got another password took the list without an error and went on
    // with the old one
    let (core, h, dir) = setup("folder-kept", OWN_HOST).await;
    assert_eq!(core.connect().await, Connection::Connected);
    let v = core
        .save_scanner_folder(nas_folder(), Some("right"))
        .unwrap();
    assert_eq!(settle(&core).await, PanelSync::Written);
    assert_eq!(core.connect().await, Connection::Connected);
    assert_eq!(core.sync_panel().await, PanelSync::InSync);
    h.forget_profiles();
    core.save_scanner_folder(v.folders[0].folder.clone(), Some("wrong"))
        .unwrap();
    assert_eq!(settle(&core).await, PanelSync::Written);
    assert_eq!(core.connect().await, Connection::Connected);
    assert!(matches!(core.sync_panel().await, PanelSync::Failed(_)));
    let v = core.scanner_folders();
    assert_eq!(v.error, Some(t("scanfolder.not_taken")));
    assert!(!v.folders[0].on_panel);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_new_account_makes_a_new_entry_on_the_panel() {
    // the scanner checks the account of an entry it does not know
    let (core, h, dir) = setup("folder-entry", OWN_HOST).await;
    assert_eq!(core.connect().await, Connection::Connected);
    core.save_scanner_folder(nas_folder(), Some("one")).unwrap();
    settle(&core).await;
    let entry = |h: &FakeHandle| panel(h).last().unwrap().clone();
    let (first, count) = (entry(&h), panel(&h).len());
    let stored = || core.settings().scanner_folders[0].clone();

    // other settings keep it, so that a folder chosen on the panel stays chosen
    let mut f = stored();
    f.turn = !f.turn;
    core.save_scanner_folder(f, None).unwrap();
    settle(&core).await;
    assert_eq!(entry(&h).0, first.0);

    core.save_scanner_folder(stored(), Some("two")).unwrap();
    settle(&core).await;
    let second = entry(&h);
    assert_ne!(second.0, first.0);
    let mut f = stored();
    f.user = "someone".into();
    core.save_scanner_folder(f, None).unwrap();
    settle(&core).await;
    assert_ne!(entry(&h).0, second.0);
    assert_eq!(panel(&h).len(), count, "in place of the old one");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_button_press_on_a_network_folder_scans_nothing_here() {
    let (core, h, dir) = setup("folder-button", OWN_HOST).await;
    assert_eq!(core.connect().await, Connection::Connected);
    core.save_scanner_folder(nas_folder(), Some("x")).unwrap();
    assert_eq!(settle(&core).await, PanelSync::Written);
    assert_eq!(core.connect().await, Connection::Connected);
    let id = core.settings().scanner_folders[0].panel_id(OWN_PROF);
    h.select_profile(&id);
    let active = core.settings().profile;
    let r = core.scan(Trigger::Button).await;
    assert!(r.pages.is_empty() && r.error.is_some());
    assert_eq!(core.settings().profile, active);
    let _ = std::fs::remove_dir_all(&dir);
}
