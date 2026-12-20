//! Before an update installs, the app's own files are copied aside: if the new version should
//! ever misread them, the old state is still there (`backups/vor-update-<when>-<version>/`).
//! Only the newest few are kept; they are small.

use std::path::{Path, PathBuf};

/// The files that make up the app's state.
pub const FILES: [&str; 3] = ["settings.json", "identity.json", "scanner.json"];
/// Pre-update copies kept.
pub const KEEP: usize = 3;
const PREFIX: &str = "vor-update-";

/// Copies the app's files from `base` into a new folder under `base/backups`, named by `stamp`
/// (sortable, e.g. `20261213-071500`) and the `version` being replaced, then drops all but the
/// newest [`KEEP`] such folders. Files that do not exist are skipped. Returns the new folder.
pub fn save(base: &Path, version: &str, stamp: &str) -> std::io::Result<PathBuf> {
    let backups = base.join("backups");
    let dir = backups.join(format!("{PREFIX}{stamp}-{version}"));
    std::fs::create_dir_all(&dir)?;
    for name in FILES {
        let from = base.join(name);
        if from.is_file() {
            std::fs::copy(&from, dir.join(name))?;
        }
    }
    let mut old: Vec<PathBuf> = std::fs::read_dir(&backups)?
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().starts_with(PREFIX) && e.path().is_dir())
        .map(|e| e.path())
        .collect();
    old.sort();
    let surplus = old.len().saturating_sub(KEEP);
    for d in old.into_iter().take(surplus) {
        let _ = std::fs::remove_dir_all(d);
    }
    Ok(dir)
}

/// Name of the note an update leaves for the new version.
const MARKER: &str = "update-laeuft.txt";

/// Notes, right before the installer runs, which version is being replaced: the new version
/// finds it on its first start (see [`take_marker`]).
pub fn write_marker(base: &Path, from_version: &str) -> std::io::Result<()> {
    std::fs::create_dir_all(base)?;
    std::fs::write(base.join(MARKER), from_version)
}

/// The version an update replaced, once: the note is removed. `None` on an ordinary start.
pub fn take_marker(base: &Path) -> Option<String> {
    let path = base.join(MARKER);
    let text = std::fs::read_to_string(&path).ok()?;
    let _ = std::fs::remove_file(&path);
    let version = text.trim();
    (!version.is_empty()).then(|| version.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_new_version_learns_once_that_it_came_by_update() {
        let b = base("marker");
        assert_eq!(take_marker(&b), None);
        write_marker(&b, "0.3.0").unwrap();
        assert_eq!(take_marker(&b), Some("0.3.0".into()));
        // only once: the next start is an ordinary one
        assert_eq!(take_marker(&b), None);
        let _ = std::fs::remove_dir_all(&b);
    }

    fn base(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("lectoscan-upd-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn the_app_files_are_copied_aside() {
        let b = base("copy");
        std::fs::write(b.join("settings.json"), "{\"dpi\":600}").unwrap();
        std::fs::write(b.join("identity.json"), "{\"host\":1}").unwrap();
        // scanner.json missing: skipped
        let dir = save(&b, "0.3.0", "20261213-071500").unwrap();
        assert_eq!(
            dir,
            b.join("backups").join("vor-update-20261213-071500-0.3.0")
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("settings.json")).unwrap(),
            "{\"dpi\":600}"
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("identity.json")).unwrap(),
            "{\"host\":1}"
        );
        assert!(!dir.join("scanner.json").exists());
        // the originals stay
        assert!(b.join("settings.json").is_file());
        let _ = std::fs::remove_dir_all(&b);
    }

    #[test]
    fn only_the_newest_copies_are_kept_and_other_backups_stay() {
        let b = base("keep");
        std::fs::write(b.join("settings.json"), "{}").unwrap();
        // a user-list backup from pairing lives in the same folder and must stay
        std::fs::create_dir_all(b.join("backups")).unwrap();
        std::fs::write(
            b.join("backups").join("benutzerliste-2026-12-13.json"),
            "[]",
        )
        .unwrap();
        for (stamp, v) in [
            ("20261201-100000", "0.3.0"),
            ("20261205-100000", "0.3.1"),
            ("20261210-100000", "0.4.0"),
            ("20261213-100000", "0.4.1"),
        ] {
            save(&b, v, stamp).unwrap();
        }
        let mut names: Vec<String> = std::fs::read_dir(b.join("backups"))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(
            names,
            [
                "benutzerliste-2026-12-13.json",
                "vor-update-20261205-100000-0.3.1",
                "vor-update-20261210-100000-0.4.0",
                "vor-update-20261213-100000-0.4.1",
            ]
        );
        let _ = std::fs::remove_dir_all(&b);
    }
}
