//! Taking over what the app left behind under its old name, Onyxscan.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use lectoscan_app::core::{AppDirs, Core};
use lectoscan_app::legacy::{
    self, AutostartEntry, FolderMove, OldInstall, adopt_old_folder, copy_secrets, move_autostart,
};
use lectoscan_app::secrets::{AUTOMATION, Kind, MemoryStore, SecretStore};

fn temp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("lectoscan-legacy-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// An app folder as the old name left it (made-up content).
fn old_folder(root: &Path) -> PathBuf {
    let old = root.join("Onyxscan");
    std::fs::create_dir_all(old.join("backups")).unwrap();
    std::fs::create_dir_all(old.join("logs")).unwrap();
    std::fs::write(old.join("settings.json"), r#"{"dpi":300}"#).unwrap();
    std::fs::write(old.join("identity.json"), r#"{"made":"up"}"#).unwrap();
    std::fs::write(old.join("scanner.json"), r#"{"ip":"192.0.2.41"}"#).unwrap();
    std::fs::write(old.join("history.json"), "[]").unwrap();
    std::fs::write(
        old.join("backups").join("benutzerliste-2026-12-01.json"),
        "{}",
    )
    .unwrap();
    std::fs::write(old.join("logs").join("onyxscan.log"), "started\n").unwrap();
    old
}

fn read(p: &Path) -> String {
    std::fs::read_to_string(p).unwrap()
}

#[test]
fn old_folder_is_copied_whole_and_kept() {
    let root = temp("copy");
    let old = old_folder(&root);
    let new = root.join("Lectoscan");
    assert_eq!(
        adopt_old_folder(&old, &new),
        FolderMove::Copied { from: old.clone() }
    );
    for f in [
        "settings.json",
        "identity.json",
        "scanner.json",
        "history.json",
        "backups/benutzerliste-2026-12-01.json",
        "logs/onyxscan.log",
    ] {
        assert_eq!(read(&new.join(f)), read(&old.join(f)), "{f}");
    }
    // the old folder stays as it was, and no half copy is left behind
    assert_eq!(read(&old.join("settings.json")), r#"{"dpi":300}"#);
    assert!(!root.join("Lectoscan.copying").exists());
    // a second start finds the new folder and does nothing
    assert_eq!(adopt_old_folder(&old, &new), FolderMove::Nothing);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn an_existing_new_folder_is_never_overwritten() {
    let root = temp("keep");
    let old = old_folder(&root);
    let new = root.join("Lectoscan");
    std::fs::create_dir_all(&new).unwrap();
    std::fs::write(new.join("settings.json"), r#"{"dpi":600}"#).unwrap();
    assert_eq!(adopt_old_folder(&old, &new), FolderMove::Nothing);
    assert_eq!(read(&new.join("settings.json")), r#"{"dpi":600}"#);
    assert!(!new.join("identity.json").exists());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn an_empty_new_folder_takes_the_copy() {
    // as systemd's StateDirectory makes it before the first start
    let root = temp("empty");
    let old = old_folder(&root);
    let new = root.join("lectoscan");
    std::fs::create_dir_all(&new).unwrap();
    assert!(matches!(
        adopt_old_folder(&old, &new),
        FolderMove::Copied { .. }
    ));
    assert_eq!(read(&new.join("identity.json")), r#"{"made":"up"}"#);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn without_an_old_folder_nothing_happens() {
    let root = temp("none");
    let new = root.join("Lectoscan");
    assert_eq!(
        adopt_old_folder(&root.join("Onyxscan"), &new),
        FolderMove::Nothing
    );
    assert!(!new.exists());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn the_copied_folder_is_the_apps_folder() {
    let root = temp("core");
    let old = old_folder(&root);
    std::fs::write(old.join("settings.json"), r#"{"dpi":200,"autostart":true}"#).unwrap();
    let new = root.join("Lectoscan");
    adopt_old_folder(&old, &new);
    let core = Core::new(AppDirs { base: new.clone() });
    assert_eq!(core.settings().dpi, 200);
    assert!(core.settings().autostart);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn secrets_are_copied_when_missing_and_kept_in_the_old_store() {
    let old = MemoryStore::default();
    let new = MemoryStore::default();
    old.set(Kind::PdfPassword, "p1", "made-up-pw").unwrap();
    old.set(Kind::PaperlessToken, "p2", "made-up-token")
        .unwrap();
    old.set(Kind::ApiToken, AUTOMATION, "made-up-api").unwrap();
    old.set(Kind::MqttPassword, AUTOMATION, "made-up-mqtt")
        .unwrap();
    old.set(Kind::PdfPassword, "gone", "not-a-profile").unwrap();
    // the new store's own value wins
    new.set(Kind::PaperlessToken, "p2", "newer-token").unwrap();
    let ids = ["p1".to_owned(), "p2".to_owned()];
    let done = copy_secrets(&old, &new, &ids);
    assert_eq!(done.copied, 3);
    assert!(done.failed.is_empty());
    assert_eq!(
        new.get(Kind::PdfPassword, "p1").unwrap().as_deref(),
        Some("made-up-pw")
    );
    assert_eq!(
        new.get(Kind::PaperlessToken, "p2").unwrap().as_deref(),
        Some("newer-token")
    );
    assert_eq!(
        new.get(Kind::ApiToken, AUTOMATION).unwrap().as_deref(),
        Some("made-up-api")
    );
    assert_eq!(
        new.get(Kind::MqttPassword, AUTOMATION).unwrap().as_deref(),
        Some("made-up-mqtt")
    );
    assert_eq!(new.get(Kind::PdfPassword, "gone").unwrap(), None);
    assert_eq!(
        old.get(Kind::PdfPassword, "p1").unwrap().as_deref(),
        Some("made-up-pw")
    );
    // a second run copies nothing
    assert_eq!(copy_secrets(&old, &new, &ids).copied, 0);
}

#[test]
fn a_broken_store_is_reported_not_fatal() {
    let old = MemoryStore::broken("test: no credential store");
    let new = MemoryStore::default();
    let done = copy_secrets(&old, &new, &["p1".to_owned()]);
    assert_eq!(done.copied, 0);
    assert_eq!(done.failed.len(), 4);
}

#[test]
fn the_core_copies_the_secrets_of_its_profiles() {
    let root = temp("core-secrets");
    let core = Core::new(AppDirs {
        base: root.join("Lectoscan"),
    })
    .with_secret_store(Arc::new(MemoryStore::default()));
    let id = core.settings().profiles[0].id.clone();
    let old = MemoryStore::default();
    old.set(Kind::PdfPassword, &id, "made-up-pw").unwrap();
    assert_eq!(core.copy_old_secrets(&old).copied, 1);
    assert_eq!(
        core.secret_store()
            .get(Kind::PdfPassword, &id)
            .unwrap()
            .as_deref(),
        Some("made-up-pw")
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// An autostart entry that records what is done with it.
struct Entry {
    present: RefCell<bool>,
    calls: RefCell<Vec<&'static str>>,
}

impl Entry {
    fn new(present: bool) -> Entry {
        Entry {
            present: RefCell::new(present),
            calls: RefCell::new(Vec::new()),
        }
    }
}

impl AutostartEntry for Entry {
    fn present(&self) -> Result<bool, String> {
        Ok(*self.present.borrow())
    }
    fn add(&self) -> Result<(), String> {
        self.calls.borrow_mut().push("add");
        *self.present.borrow_mut() = true;
        Ok(())
    }
    fn remove(&self) -> Result<(), String> {
        self.calls.borrow_mut().push("remove");
        *self.present.borrow_mut() = false;
        Ok(())
    }
}

#[test]
fn the_old_autostart_entry_is_replaced_by_the_own_one() {
    let (old, new) = (Entry::new(true), Entry::new(false));
    assert_eq!(move_autostart(&old, &new, true), Ok(true));
    assert_eq!(*old.calls.borrow(), ["remove"]);
    assert_eq!(*new.calls.borrow(), ["add"]);
}

#[test]
fn autostart_off_only_removes_the_old_entry() {
    let (old, new) = (Entry::new(true), Entry::new(false));
    assert_eq!(move_autostart(&old, &new, false), Ok(true));
    assert_eq!(*old.calls.borrow(), ["remove"]);
    assert!(new.calls.borrow().is_empty());
}

#[test]
fn without_an_old_entry_nothing_changes() {
    let (old, new) = (Entry::new(false), Entry::new(false));
    assert_eq!(move_autostart(&old, &new, true), Ok(false));
    assert!(old.calls.borrow().is_empty());
    assert!(new.calls.borrow().is_empty());
    // an own entry already there is not added twice
    let (old, new) = (Entry::new(true), Entry::new(true));
    assert_eq!(move_autostart(&old, &new, true), Ok(true));
    assert!(new.calls.borrow().is_empty());
}

#[test]
fn the_old_installation_is_found() {
    let root = temp("install");
    assert_eq!(legacy::old_install(Some(&root), &root), None);
    if cfg!(windows) {
        let dir = root.join("Onyxscan");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("onyxscan-app.exe"), "").unwrap();
        assert_eq!(
            legacy::old_install(Some(&root), &root),
            Some(OldInstall {
                uninstaller: None,
                package: None
            })
        );
        std::fs::write(dir.join("uninstall.exe"), "").unwrap();
        assert_eq!(
            legacy::old_install(Some(&root), &root),
            Some(OldInstall {
                uninstaller: Some(dir.join("uninstall.exe")),
                package: None
            })
        );
    } else if cfg!(target_os = "macos") {
        // the old name was never released for macOS: nothing to look for
        std::fs::create_dir_all(root.join("usr/bin")).unwrap();
        std::fs::write(root.join("usr/bin/onyxscan-app"), "").unwrap();
        assert_eq!(legacy::old_install(None, &root), None);
    } else {
        std::fs::create_dir_all(root.join("usr/bin")).unwrap();
        std::fs::write(root.join("usr/bin/onyxscan-app"), "").unwrap();
        assert_eq!(
            legacy::old_install(None, &root),
            Some(OldInstall {
                uninstaller: None,
                package: Some("onyxscan".to_owned())
            })
        );
    }
    let _ = std::fs::remove_dir_all(&root);
}
