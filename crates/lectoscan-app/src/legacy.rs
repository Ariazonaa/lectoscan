//! Taking over what the app left behind under its old name, Onyxscan (until 0.1.2): the app
//! folder, the secrets in the credential store, the autostart entry, the old installation and
//! the `ONYXSCAN_*` environment variables. Everything old is only read or copied, never changed,
//! except the old autostart entry, which would start the old app.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::core::AppDirs;
use crate::secrets::{AUTOMATION, Kind, SecretStore};

/// The app's old name.
pub const OLD_NAME: &str = "Onyxscan";
/// Prefix of the environment variables under the old name.
pub const OLD_ENV_PREFIX: &str = "ONYXSCAN_";
/// Prefix of the environment variables.
pub const ENV_PREFIX: &str = "LECTOSCAN_";

/// The `LECTOSCAN_*` variables to set from `vars`: each `ONYXSCAN_*` one whose new name is not
/// set there itself, with its value.
pub fn old_env(vars: impl IntoIterator<Item = (OsString, OsString)>) -> Vec<(String, OsString)> {
    let vars: Vec<(OsString, OsString)> = vars.into_iter().collect();
    let is_set = |name: &str| vars.iter().any(|(k, _)| k.to_str() == Some(name));
    let mut out: Vec<(String, OsString)> = vars
        .iter()
        .filter_map(|(k, v)| {
            let rest = k.to_str()?.strip_prefix(OLD_ENV_PREFIX)?;
            let new = format!("{ENV_PREFIX}{rest}");
            (!rest.is_empty() && !is_set(&new)).then(|| (new, v.clone()))
        })
        .collect();
    out.sort();
    out
}

/// Sets every `LECTOSCAN_*` variable that is not set from its `ONYXSCAN_*` one (see [`old_env`]),
/// so everything after reads the new names only. Returns the names set, for the log.
///
/// # Safety
///
/// Changes the process environment: call it first thing in `main`, before any other thread
/// (an async runtime included) is started.
pub unsafe fn adopt_old_env() -> Vec<String> {
    let set = old_env(std::env::vars_os());
    for (name, value) in &set {
        // SAFETY: the caller guarantees that no other thread runs yet.
        unsafe { std::env::set_var(name, value) };
    }
    set.into_iter().map(|(name, _)| name).collect()
}

/// The app folder of the old name: Windows `%APPDATA%\Onyxscan`, Linux `~/.config/onyxscan`
/// (next to the folder of [`AppDirs::standard`]). macOS never had the old name; its folder
/// would be `~/Library/Application Support/Onyxscan`.
pub fn old_dirs() -> AppDirs {
    let new = AppDirs::standard().base;
    let name = if cfg!(any(windows, target_os = "macos")) {
        "Onyxscan"
    } else {
        "onyxscan"
    };
    AppDirs {
        base: new.with_file_name(name),
    }
}

/// What [`adopt_old_folder`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FolderMove {
    /// The old folder was copied into the new one (which did not exist or was empty).
    Copied {
        /// The old folder.
        from: PathBuf,
    },
    /// Nothing to do: the new folder has files, or there is no old one.
    Nothing,
    /// The old folder is there but could not be copied (in English, for the log); the new
    /// folder stays as it was.
    Failed(String),
}

/// Whether `dir` is missing or holds nothing.
fn missing_or_empty(dir: &Path) -> bool {
    match std::fs::read_dir(dir) {
        Ok(mut entries) => entries.next().is_none(),
        Err(_) => !dir.exists(),
    }
}

/// Copies the folder `old` (settings, identity, scanner, history, backups, logs, everything in
/// it) to `new` when `new` does not exist or is empty; never overwrites anything and leaves `old`
/// as it is. The copy goes into a folder next to `new` first and takes its name only when it is
/// complete, so a copy cut short never looks like the app folder.
pub fn adopt_old_folder(old: &Path, new: &Path) -> FolderMove {
    if !old.is_dir() || !missing_or_empty(new) {
        return FolderMove::Nothing;
    }
    let fail = |what: &str, e: std::io::Error| {
        FolderMove::Failed(format!("{what} {}: {e}", old.display()))
    };
    // The old folder may be there but closed to us (another user's service folder).
    if let Err(e) = std::fs::read_dir(old) {
        return fail("cannot read", e);
    }
    let mut part = new.as_os_str().to_owned();
    part.push(".copying");
    let part = PathBuf::from(part);
    let _ = std::fs::remove_dir_all(&part);
    if let Err(e) = copy_dir(old, &part) {
        let _ = std::fs::remove_dir_all(&part);
        return fail("cannot copy", e);
    }
    // an empty new folder (as systemd's StateDirectory makes it) gives way to the copy
    if (new.exists() && std::fs::remove_dir(new).is_err()) || std::fs::rename(&part, new).is_err() {
        let _ = std::fs::remove_dir_all(&part);
        return FolderMove::Failed(format!(
            "cannot put the copy of {} in place at {}",
            old.display(),
            new.display()
        ));
    }
    FolderMove::Copied {
        from: old.to_path_buf(),
    }
}

/// Copies the files and folders in `from` into the new folder `to` (links and other special
/// entries are left out).
fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let target = to.join(entry.file_name());
        if kind.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else if kind.is_file() {
            std::fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}

/// What [`copy_secrets`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SecretsCopy {
    /// Secrets copied.
    pub copied: usize,
    /// Secrets that could not be read or written, in English for the log.
    pub failed: Vec<String>,
}

/// Copies the secrets of the profiles `profile_ids` (PDF passwords, Paperless-ngx tokens) and
/// of the automation (API token, MQTT password) from the store of the old name to `new`, each
/// only when `new` has none of its own; the old entries stay.
pub fn copy_secrets(
    old: &dyn SecretStore,
    new: &dyn SecretStore,
    profile_ids: &[String],
) -> SecretsCopy {
    let mut wanted: Vec<(Kind, &str)> = Vec::new();
    for id in profile_ids {
        wanted.push((Kind::PdfPassword, id));
        wanted.push((Kind::PaperlessToken, id));
    }
    wanted.push((Kind::ApiToken, AUTOMATION));
    wanted.push((Kind::MqttPassword, AUTOMATION));
    let mut done = SecretsCopy::default();
    for (kind, id) in wanted {
        let step = || -> Result<bool, String> {
            if new.get(kind, id)?.is_some() {
                return Ok(false);
            }
            match old.get(kind, id)? {
                Some(secret) => new.set(kind, id, &secret).map(|()| true),
                None => Ok(false),
            }
        };
        match step() {
            Ok(true) => done.copied += 1,
            Ok(false) => {}
            Err(e) => done.failed.push(format!("{kind:?} of {id}: {e}")),
        }
    }
    done
}

/// An entry that starts an app with the system (Windows: the Run key of the current user;
/// Linux: a desktop file in `~/.config/autostart`).
pub trait AutostartEntry {
    /// Whether the entry is there.
    fn present(&self) -> Result<bool, String>;
    /// Adds the entry.
    fn add(&self) -> Result<(), String>;
    /// Removes the entry.
    fn remove(&self) -> Result<(), String>;
}

/// Removes the autostart entry of the old name if it is there and then, when the user wants
/// to start with the system (`want`), adds the app's own entry if it is missing. Returns whether
/// an old entry was removed.
pub fn move_autostart(
    old: &dyn AutostartEntry,
    new: &dyn AutostartEntry,
    want: bool,
) -> Result<bool, String> {
    if !old.present()? {
        return Ok(false);
    }
    old.remove()?;
    if want && !new.present()? {
        new.add()?;
    }
    Ok(true)
}

/// The app under its old name, still installed on this computer.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct OldInstall {
    /// Windows: its uninstaller, started only by the user's click.
    pub uninstaller: Option<PathBuf>,
    /// Linux: the name of its package, to remove with the package manager.
    pub package: Option<String>,
}

/// The old installation: Windows `<local_app_data>\Onyxscan\onyxscan-app.exe` (the installer's
/// folder, its uninstaller next to it); Linux `<root>/usr/bin/onyxscan-app` (the `.deb` and
/// `.rpm` package `onyxscan`). `None` when it is not there, and always on macOS, where the old
/// name was never released.
pub fn old_install(local_app_data: Option<&Path>, root: &Path) -> Option<OldInstall> {
    if cfg!(target_os = "macos") {
        None
    } else if cfg!(windows) {
        let dir = local_app_data?.join("Onyxscan");
        dir.join("onyxscan-app.exe").is_file().then(|| OldInstall {
            uninstaller: Some(dir.join("uninstall.exe")).filter(|u| u.is_file()),
            package: None,
        })
    } else {
        root.join("usr/bin/onyxscan-app")
            .is_file()
            .then(|| OldInstall {
                uninstaller: None,
                package: Some("onyxscan".to_owned()),
            })
    }
}

/// [`old_install`] on this computer.
pub fn find_old_install() -> Option<OldInstall> {
    old_install(dirs::data_local_dir().as_deref(), Path::new("/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn os(pairs: &[(&str, &str)]) -> Vec<(OsString, OsString)> {
        pairs
            .iter()
            .map(|(k, v)| (OsString::from(k), OsString::from(v)))
            .collect()
    }

    #[test]
    fn old_variables_fill_in_only_what_is_not_set() {
        let got = old_env(os(&[
            ("ONYXSCAN_CONFIG", "/old"),
            ("ONYXSCAN_API", "on"),
            ("LECTOSCAN_API", "off"),
            ("ONYXSCAN_", "x"),
            ("PATH", "/bin"),
        ]));
        assert_eq!(
            got,
            [("LECTOSCAN_CONFIG".to_owned(), OsString::from("/old"))]
        );
    }

    #[test]
    fn old_folder_sits_next_to_the_new_one() {
        let new = AppDirs::standard().base;
        let old = old_dirs().base;
        assert_eq!(old.parent(), new.parent());
        assert!(old.ends_with(if cfg!(any(windows, target_os = "macos")) {
            "Onyxscan"
        } else {
            "onyxscan"
        }));
    }
}
