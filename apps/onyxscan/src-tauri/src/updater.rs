//! In-app updates.
//!
//! An update is the ordinary installer of a GitHub release (NSIS on Windows; AppImage, `.deb` or
//! `.rpm` on Linux). Before running it the app checks its minisign signature against the public
//! key compiled in from `tauri.conf.json` (`plugins.updater.pubkey`): a download swapped on the
//! way never reaches the installer. The private key lives only in the release workflow's
//! secrets. `latest.json` on the release names the version and where its files are.
//!
//! The rules:
//!
//! - **Looking is automatic, installing never is.** With the setting on, Onyxscan looks shortly
//!   after starting and then once a day; a new version shows as a note in the window. It installs
//!   only after a click.
//! - **Never in the middle of work.** No install while a scan or a save runs or scanned pages
//!   wait unsaved (checked by the caller, again right before installing).
//! - **Nothing of the user's is lost.** The app's files are copied aside first
//!   (`backups/vor-update-…`), and settings are read value by value, so a new version that cannot
//!   read one value keeps all others ([`onyxscan_app::settings`]).
//!
//! Before the repository is public the endpoint does not exist yet: a check then reports that no
//! release was found, and the background check stays quiet.

use std::sync::Mutex;
use std::time::Duration;

use serde::Serialize;
#[cfg(feature = "fake")]
use tauri::Url;
use tauri::{AppHandle, Manager};
use tauri_plugin_updater::{Error, Update, UpdaterExt};

/// First look after starting (the scanner connection goes first), then once a day.
const FIRST_CHECK: Duration = Duration::from_secs(30);
const INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);
const TIMEOUT: Duration = Duration::from_secs(60);

/// What the window shows about updates.
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct UpdateInfo {
    /// The running version.
    pub current: String,
    /// A newer version, if one was found.
    pub version: Option<String>,
    /// Its release notes.
    pub notes: Option<String>,
}

/// The update found last, kept for installing it.
#[derive(Default)]
pub struct UpdateState {
    found: Mutex<Option<Update>>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

fn current(app: &AppHandle) -> String {
    app.package_info().version.to_string()
}

/// German message for an updater error.
fn message(e: &Error) -> String {
    match e {
        Error::ReleaseNotFound => "Keine Veröffentlichung gefunden.".into(),
        Error::Reqwest(_) | Error::Network(_) => {
            "Keine Verbindung zum Update-Server. Später noch einmal versuchen.".into()
        }
        Error::Minisign(_) | Error::Base64(_) | Error::SignatureUtf8(_) => {
            "Update nicht installiert: Die Signatur stimmt nicht. Die Datei ist beschädigt oder \
             wurde verändert."
                .into()
        }
        Error::AuthenticationFailed => {
            "Update nicht installiert: Die Passwortabfrage wurde abgebrochen.".into()
        }
        Error::TargetNotFound(_) | Error::TargetsNotFound(_) => {
            "Für dieses System gibt es in der neuen Version kein Paket.".into()
        }
        other => format!("Update fehlgeschlagen: {other}"),
    }
}

fn updater(app: &AppHandle) -> Result<tauri_plugin_updater::Updater, String> {
    #[allow(unused_mut)]
    let mut b = app.updater_builder().timeout(TIMEOUT);
    // test builds can point at a local server (http only works in debug builds)
    #[cfg(feature = "fake")]
    if let Some(url) = std::env::var("ONYXSCAN_UPDATE_URL")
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
    let info = UpdateInfo {
        current: current(app),
        version: found.as_ref().map(|u| u.version.clone()),
        notes: found.as_ref().and_then(|u| u.body.clone()),
    };
    *lock(&app.state::<UpdateState>().found) = found;
    Ok(info)
}

/// What is known without asking again.
pub fn known(app: &AppHandle) -> UpdateInfo {
    let state = app.state::<UpdateState>();
    let found = lock(&state.found);
    UpdateInfo {
        current: current(app),
        version: found.as_ref().map(|u| u.version.clone()),
        notes: found.as_ref().and_then(|u| u.body.clone()),
    }
}

/// Looks shortly after starting and then once a day while `enabled()` says so; calls `found`
/// when a newer version turns up. Failures stay quiet: the next look tries again.
pub fn check_in_background(
    app: AppHandle,
    enabled: impl Fn(&AppHandle) -> bool + Send + 'static,
    found: impl Fn(&AppHandle, &UpdateInfo) + Send + 'static,
) {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(FIRST_CHECK).await;
        loop {
            if enabled(&app)
                && let Ok(info) = check(&app).await
                && info.version.is_some()
            {
                found(&app, &info);
            }
            tokio::time::sleep(INTERVAL).await;
        }
    });
}

/// Downloads, verifies and installs the update found last (looking again if none is known).
/// `backup` copies the app's files aside first; `still_free` is asked once more right before the
/// installer runs, since a download takes long enough for a scan to have started. On Windows the
/// installer ends the app and starts the new version; elsewhere the app restarts itself.
pub async fn install(
    app: &AppHandle,
    backup: impl FnOnce(&str) -> Result<(), String>,
    still_free: impl Fn() -> Result<(), String>,
) -> Result<(), String> {
    let known = lock(&app.state::<UpdateState>().found).clone();
    let update = match known {
        Some(u) => u,
        None => {
            check(app).await?;
            lock(&app.state::<UpdateState>().found)
                .clone()
                .ok_or("Onyxscan ist auf dem neuesten Stand.")?
        }
    };
    let bytes = update
        .download(|_, _| {}, || {})
        .await
        .map_err(|e| message(&e))?;
    still_free()?;
    backup(&update.current_version)?;
    update.install(&bytes).map_err(|e| message(&e))?;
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
        assert!(message(&Error::AuthenticationFailed).contains("Passwortabfrage"));
        assert!(message(&Error::TargetNotFound("windows-x86_64".into())).contains("kein Paket"));
        assert!(message(&Error::EmptyEndpoints).starts_with("Update fehlgeschlagen"));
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
    fn the_updater_trusts_only_the_onyxscan_key_over_https() {
        let conf: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let up = &conf["plugins"]["updater"];
        let endpoint = up["endpoints"][0].as_str().unwrap();
        assert!(
            endpoint.starts_with("https://github.com/Ariazonaa/onyxscan/"),
            "{endpoint}"
        );
        assert!(up["pubkey"].as_str().is_some_and(|k| !k.is_empty()));
        assert!(up.get("dangerousInsecureTransportProtocol").is_none());
    }
}
