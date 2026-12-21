//! Starting at login on macOS (see `lectoscan_app::launch_agent`), in a temporary folder: never
//! the user's own LaunchAgents.

use std::path::PathBuf;

use lectoscan_app::launch_agent::{LaunchAgent, OLD_LABEL, migrate};
use lectoscan_app::legacy::AutostartEntry as _;

fn agent(name: &str) -> LaunchAgent {
    let dir = std::env::temp_dir().join(format!("lectoscan-agents-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    LaunchAgent {
        dir,
        label: "app.lectoscan.desktop".into(),
        program: PathBuf::from("/Applications/Lectoscan & Co.app/Contents/MacOS/lectoscan-app"),
        args: vec!["--autostart".into()],
        bundle: "app.lectoscan.desktop".into(),
    }
}

fn write_old(a: &LaunchAgent) -> PathBuf {
    std::fs::create_dir_all(&a.dir).unwrap();
    let old = a.dir.join(format!("{OLD_LABEL}.plist"));
    std::fs::write(
        &old,
        "<plist><dict><key>Label</key><string>Lectoscan</string></dict></plist>",
    )
    .unwrap();
    old
}

#[test]
fn the_entry_names_the_app_bundle_for_the_login_items() {
    let a = agent("plist");
    assert_eq!(a.file(), a.dir.join("app.lectoscan.desktop.plist"));
    let p = a.plist();
    assert!(
        p.starts_with("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist"),
        "{p}"
    );
    assert!(
        p.contains("<key>Label</key>\n\t<string>app.lectoscan.desktop</string>"),
        "{p}"
    );
    assert!(
        p.contains("<key>AssociatedBundleIdentifiers</key>\n\t<array>\n\t\t<string>app.lectoscan.desktop</string>\n\t</array>"),
        "{p}"
    );
    // the program and its argument, each a string of its own, the path escaped
    assert!(
        p.contains("\t\t<string>/Applications/Lectoscan &amp; Co.app/Contents/MacOS/lectoscan-app</string>\n\t\t<string>--autostart</string>"),
        "{p}"
    );
    assert!(p.contains("<key>RunAtLoad</key>\n\t<true/>"), "{p}");
}

#[test]
fn adding_and_removing_writes_the_file() {
    let a = agent("add");
    assert_eq!(a.present(), Ok(false));
    a.add().unwrap();
    assert_eq!(a.present(), Ok(true));
    assert_eq!(std::fs::read_to_string(a.file()).unwrap(), a.plist());
    a.remove().unwrap();
    assert_eq!(a.present(), Ok(false));
    a.remove().unwrap();
    let _ = std::fs::remove_dir_all(&a.dir);
}

#[test]
fn the_old_entry_is_replaced_when_starting_at_login_is_on() {
    let a = agent("migrate-on");
    let old = write_old(&a);
    assert_eq!(migrate(&a, true), Ok(true));
    assert!(!old.exists(), "the old entry goes");
    assert_eq!(std::fs::read_to_string(a.file()).unwrap(), a.plist());
    // nothing old left: nothing changes
    assert_eq!(migrate(&a, true), Ok(false));
    assert!(a.file().is_file());
    let _ = std::fs::remove_dir_all(&a.dir);
}

#[test]
fn the_old_entry_only_goes_when_starting_at_login_is_off() {
    let a = agent("migrate-off");
    let old = write_old(&a);
    assert_eq!(migrate(&a, false), Ok(true));
    assert!(!old.exists());
    assert!(!a.file().exists(), "no new entry without the setting");
    // without an old entry nothing is written either
    assert_eq!(migrate(&a, true), Ok(false));
    assert!(!a.file().exists());
    let _ = std::fs::remove_dir_all(&a.dir);
}
