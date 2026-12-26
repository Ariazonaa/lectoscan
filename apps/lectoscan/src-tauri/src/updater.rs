//! In-app updates.
//!
//! An update is the ordinary installer of a GitHub release (NSIS on Windows; AppImage, `.deb` or
//! `.rpm` on Linux). Before running it the app checks its minisign signature against the public
//! key compiled in from `tauri.conf.json` (`plugins.updater.pubkey`): a download swapped on the
//! way never reaches the installer. The private key lives only in the release workflow's
//! secrets. `latest.json` on the release names the version and where its files are; it is not
//! signed itself, so the signature also carries the version it was made for
//! (`requireSignedVersion`): an older, genuinely signed installer cannot pose as a new version.
//! Versions not newer than the running one are never offered (no downgrades).
//!
//! The rules:
//!
//! - **Looking is automatic, installing never is.** With the setting on, Lectoscan looks shortly
//!   after starting and then once a day; a new version shows as a note in the window. It installs
//!   only after a click.
//! - **Never in the middle of work.** No install while a scan or a save runs or scanned pages
//!   wait unsaved (checked by the caller, again right before installing).
//! - **No installer to click through.** On Windows the installer runs silently (`installMode`
//!   `quiet`, possible without admin rights as Lectoscan installs for the current user) and starts
//!   the new version, which opens its window and says it was updated. Linux packages (`.deb`,
//!   `.rpm`) ask for the password through the system; an AppImage is replaced silently.
//! - **Nothing of the user's is lost.** The app's files are copied aside first
//!   (`backups/vor-update-…`), and settings are read value by value, so a new version that cannot
//!   read one value keeps all others ([`lectoscan_app::settings`]).
//!
//! Before the repository is public the endpoint does not exist yet: a check then reports that no
//! release was found, and the background check stays quiet.

use std::sync::Mutex;
use std::time::Duration;

use lectoscan_app::i18n::{t, tf};
use serde::Serialize;
use tauri::Emitter;
#[cfg(feature = "fake")]
use tauri::Url;
use tauri::{AppHandle, Manager};
use tauri_plugin_updater::{Error, Update, UpdaterExt};

/// First look after starting (the scanner connection goes first), then once a day.
const FIRST_CHECK: Duration = Duration::from_secs(30);
const INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);
const TIMEOUT: Duration = Duration::from_secs(60);
/// Put there by packages that bring Lectoscan through a package manager without `.deb` or `.rpm`
/// (packaging/aur): only that one can update the files it installed.
const MANAGED: &str = "/usr/share/lectoscan/managed-by-package-manager";

/// There in every Flatpak: the app cannot replace itself in one.
pub const FLATPAK: &str = "/.flatpak-info";

/// What the window shows about updates.
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct UpdateInfo {
    /// The running version.
    pub current: String,
    /// A newer version, if one was found.
    pub version: Option<String>,
    /// Its release notes.
    pub notes: Option<String>,
    /// This start follows an update from this version (shown once in the window).
    pub updated_from: Option<String>,
}

/// Download progress for the window.
#[derive(Debug, Clone, Serialize)]
struct Progress {
    done: u64,
    total: Option<u64>,
}

/// The update found last, kept for installing it.
#[derive(Default)]
pub struct UpdateState {
    found: Mutex<Option<Update>>,
    updated_from: Mutex<Option<String>>,
}

impl UpdateState {
    /// The state for a start that follows an update from `from` (or an ordinary one).
    pub fn after_update(from: Option<String>) -> UpdateState {
        UpdateState {
            found: Mutex::new(None),
            updated_from: Mutex::new(from),
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

fn current(app: &AppHandle) -> String {
    app.package_info().version.to_string()
}

/// The message for an updater error in the active language.
fn message(e: &Error) -> String {
    match e {
        Error::ReleaseNotFound => t("update.no_release"),
        Error::Reqwest(_) | Error::Network(_) => t("update.no_connection"),
        Error::Minisign(_)
        | Error::Base64(_)
        | Error::SignatureUtf8(_)
        | Error::MissingSignedVersion
        | Error::SignedVersionMismatch { .. } => t("update.bad_signature"),
        Error::AuthenticationFailed => t("update.password_cancelled"),
        Error::TargetNotFound(_) | Error::TargetsNotFound(_) => t("update.no_package"),
        other => tf("update.failed", &[("error", &other.to_string())]),
    }
}

fn updater(app: &AppHandle) -> Result<tauri_plugin_updater::Updater, String> {
    #[allow(unused_mut)]
    let mut b = app.updater_builder().timeout(TIMEOUT);
    // test builds can point at a local server; http needs a debug build or
    // `plugins.updater.dangerousInsecureTransportProtocol` set through `--config`
    #[cfg(feature = "fake")]
    if let Some(url) = std::env::var("LECTOSCAN_UPDATE_URL")
        .ok()
        .and_then(|u| Url::parse(&u).ok())
    {
        b = b.endpoints(vec![url]).map_err(|e| message(&e))?;
    }
    b.build().map_err(|e| message(&e))
}

/// Asks the release endpoint whether a newer version exists and remembers it.
pub async fn check(app: &AppHandle) -> Result<UpdateInfo, String> {
    let found = updater(app)?.check().await.map_err(|e| message(&e))?;
    *lock(&app.state::<UpdateState>().found) = found;
    Ok(known(app))
}

/// What is known without asking again.
pub fn known(app: &AppHandle) -> UpdateInfo {
    let state = app.state::<UpdateState>();
    let found = lock(&state.found);
    UpdateInfo {
        current: current(app),
        version: found.as_ref().map(|u| u.version.clone()),
        notes: found.as_ref().and_then(|u| u.body.clone()),
        updated_from: lock(&state.updated_from).clone(),
    }
}

/// The window has shown that Lectoscan was updated.
pub fn forget_updated(app: &AppHandle) {
    *lock(&app.state::<UpdateState>().updated_from) = None;
}

/// Looks shortly after starting and then once a day while `enabled()` says so; hands every
/// result to `report` (the log) and calls `found` when a newer version turns up. Failures stay
/// quiet in the window: the next look tries again.
pub fn check_in_background(
    app: AppHandle,
    enabled: impl Fn(&AppHandle) -> bool + Send + 'static,
    report: impl Fn(&AppHandle, &Result<UpdateInfo, String>) + Send + 'static,
    found: impl Fn(&AppHandle, &UpdateInfo) + Send + 'static,
) {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(FIRST_CHECK).await;
        loop {
            if enabled(&app) {
                let r = check(&app).await;
                report(&app, &r);
                if let Ok(info) = &r
                    && info.version.is_some()
                {
                    found(&app, info);
                }
            }
            tokio::time::sleep(INTERVAL).await;
        }
    });
}

/// Refuses when a package manager looks after the app (the file `managed` exists) or it runs from
/// a Flatpak (`flatpak` exists).
fn own_update(managed: &std::path::Path, flatpak: &std::path::Path) -> Result<(), String> {
    if flatpak.exists() {
        return Err(t("update.flatpak"));
    }
    if managed.exists() {
        return Err(t("update.managed"));
    }
    Ok(())
}

/// Downloads, verifies and installs the update found last (looking again if none is known),
/// telling the window how far the download is. `prepare` copies the app's files aside and notes
/// the update for the new version; `withdraw` takes that note back when installing fails.
/// `still_free` is asked once more right before the installer runs, since a download takes long
/// enough for a scan to have started. On Windows the silent installer ends the app and starts the
/// new version; elsewhere the app restarts itself.
pub async fn install(
    app: &AppHandle,
    prepare: impl FnOnce(&str) -> Result<(), String>,
    withdraw: impl FnOnce(),
    still_free: impl Fn() -> Result<(), String>,
) -> Result<(), String> {
    own_update(std::path::Path::new(MANAGED), std::path::Path::new(FLATPAK))?;
    let known = lock(&app.state::<UpdateState>().found).clone();
    let update = match known {
        Some(u) => u,
        None => {
            check(app).await?;
            lock(&app.state::<UpdateState>().found)
                .clone()
                .ok_or_else(|| t("update.up_to_date"))?
        }
    };
    let mut done = 0u64;
    let mut shown = 0u64;
    let bytes = update
        .download(
            |chunk, total| {
                done += chunk as u64;
                // about every 2 % (or 256 KB without a known size)
                let step = total.map_or(256 * 1024, |t| (t / 50).max(1));
                if done - shown >= step || total == Some(done) {
                    shown = done;
                    let _ = app.emit("update-progress", Progress { done, total });
                }
            },
            || {},
        )
        .await
        .map_err(|e| message(&e))?;
    still_free()?;
    prepare(&update.current_version)?;
    if let Err(e) = update.install(&bytes) {
        withdraw();
        return Err(message(&e));
    }
    app.restart();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_are_german_and_name_the_cause() {
        assert_eq!(
            message(&Error::ReleaseNotFound),
            "Keine Veröffentlichung gefunden."
        );
        assert!(message(&Error::Network("x".into())).starts_with("Keine Verbindung"));
        assert!(message(&Error::SignatureUtf8("x".into())).contains("Signatur stimmt nicht"));
        // an installer signed for another version than announced counts as a wrong signature
        assert!(message(&Error::MissingSignedVersion).contains("Signatur stimmt nicht"));
        let swapped = Error::SignedVersionMismatch {
            signed: "0.1.0".into(),
            announced: "9.0.0".into(),
        };
        assert!(message(&swapped).contains("Signatur stimmt nicht"));
        assert!(message(&Error::AuthenticationFailed).contains("Passwortabfrage"));
        assert!(message(&Error::TargetNotFound("windows-x86_64".into())).contains("kein Paket"));
        assert!(message(&Error::EmptyEndpoints).starts_with("Update fehlgeschlagen"));
    }

    #[test]
    fn a_package_manager_keeps_its_own_updates() {
        let mark = std::env::temp_dir().join(format!("lectoscan-managed-{}", std::process::id()));
        let _ = std::fs::remove_file(&mark);
        let none = mark.with_extension("none");
        assert_eq!(own_update(&mark, &none), Ok(()));
        std::fs::write(&mark, "").unwrap();
        assert!(own_update(&none, &mark).unwrap_err().contains("Flatpak"));
        assert!(
            own_update(&mark, &none)
                .unwrap_err()
                .contains("Paketverwaltung")
        );
        std::fs::remove_file(&mark).unwrap();
        // the package puts the file where the app looks
        assert!(include_str!("../../../../packaging/aur/PKGBUILD").contains(MANAGED));
    }

    #[test]
    fn the_version_has_one_source() {
        // tauri.conf.json leaves the version out, so the app takes Cargo's; package.json follows
        let conf: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        assert!(
            conf.get("version").is_none(),
            "version belongs in Cargo.toml only"
        );
        let pkg: serde_json::Value =
            serde_json::from_str(include_str!("../../package.json")).unwrap();
        assert_eq!(pkg["version"], env!("CARGO_PKG_VERSION"));
    }

    #[test]
    fn the_updater_trusts_only_the_lectoscan_key_over_https() {
        let conf: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let up = &conf["plugins"]["updater"];
        let endpoint = up["endpoints"][0].as_str().unwrap();
        assert!(
            endpoint.starts_with("https://github.com/Ariazonaa/lectoscan/"),
            "{endpoint}"
        );
        assert!(up["pubkey"].as_str().is_some_and(|k| !k.is_empty()));
        for weaker in [
            "dangerousInsecureTransportProtocol",
            "dangerousAcceptInvalidCerts",
            "dangerousAcceptInvalidHostnames",
            "allowDowngrades",
        ] {
            assert!(up.get(weaker).is_none(), "{weaker}");
        }
        // `latest.json` is not signed: only the version inside the signature ties the announced
        // version to its installer, so an old signed installer cannot pose as a new version
        assert_eq!(up["requireSignedVersion"], true);
        // no installer window to click through
        assert_eq!(up["windows"]["installMode"], "quiet");
    }

    #[test]
    fn the_workflows_pin_their_actions_and_only_the_release_job_writes() {
        // checkouts on Windows may have CRLF line ends
        let release = include_str!("../../../../.github/workflows/release.yml").replace('\r', "");
        let release = release.as_str();
        for file in [
            release,
            include_str!("../../../../.github/workflows/pages.yml"),
            include_str!("../../../../.github/workflows/pdfa.yml"),
        ] {
            for line in file.lines().filter(|l| l.contains("uses: ")) {
                // a commit SHA cannot be moved like a tag
                let action = line.split("uses: ").nth(1).unwrap();
                let sha = action.split('@').nth(1).unwrap_or("");
                let sha = sha.split_whitespace().next().unwrap_or("");
                assert!(
                    sha.len() == 40 && sha.bytes().all(|b| b.is_ascii_hexdigit()),
                    "{line}"
                );
            }
        }
        // the build jobs run third-party build scripts with a read-only token, kept nowhere
        assert!(release.contains("\npermissions:\n  contents: read\n"));
        assert_eq!(release.matches("contents: write").count(), 1);
        assert_eq!(
            release.matches("uses: actions/checkout@").count(),
            release.matches("persist-credentials: false").count()
        );
        assert!(!release.contains("pull_request"));
        // the signatures carry the version the app requires
        assert!(release.contains("version:\\Q$VERSION\\E"));
    }
}
