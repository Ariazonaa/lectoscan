//! The service loop: keep the scanner connected, wait for its Scan button, scan with the profile
//! chosen on the panel and save right away, as the desktop app does with "save right away".
//!
//! Nothing here asks anyone: a scan that cannot be saved where its profile says goes into the
//! fallback folder ([`Fallback`]), and a lost connection is opened again, for as long as the
//! service runs.

use std::path::{Path, PathBuf};
use std::time::Duration;

use onyxscan_app::core::{Connection, Core, Saved, ScanResult};
use onyxscan_app::diag::folder_name;
use onyxscan_app::profiles::{Destination, Profile};
use onyxscan_automation::hub::KeepFuture;
use onyxscan_automation::{Hub, Job, Keep, Source};
use tokio::sync::watch;

/// How the loop runs.
#[derive(Debug, Clone)]
pub struct Options {
    /// Pause before the next try while the scanner is not reachable.
    pub retry: Duration,
    /// Pause between two looks at the Scan button.
    pub poll: Duration,
}

impl Default for Options {
    /// The desktop app's timing.
    fn default() -> Options {
        Options {
            retry: Duration::from_secs(2),
            poll: onyxscan_net::DEFAULT_POLL,
        }
    }
}

/// Whether the stop was asked for (or nobody can ask any more).
fn stopped(stop: &watch::Receiver<bool>) -> bool {
    *stop.borrow() || stop.has_changed().is_err()
}

/// Waits until a stop is asked for.
async fn stop_asked(stop: &mut watch::Receiver<bool>) {
    let _ = stop.wait_for(|s| *s).await;
}

/// Waits `d`; `true` when a stop was asked for meanwhile.
async fn pause(stop: &mut watch::Receiver<bool>, d: Duration) -> bool {
    tokio::select! {
        () = tokio::time::sleep(d) => stopped(stop),
        () = stop_asked(stop) => true,
    }
}

/// Runs until `stop` turns true, then closes the session. A stop never cuts a scan or its saving
/// short: they finish first (the pages would be lost otherwise). Waiting for the scanner or for
/// the button ends at once. Scans go through `hub`, which tells the API and MQTT.
pub async fn run(hub: &Hub, mut stop: watch::Receiver<bool>, opts: &Options) {
    let core = hub.core();
    note_asking(core);
    'connect: while !stopped(&stop) {
        let c = tokio::select! {
            c = core.connect() => c,
            () = stop_asked(&mut stop) => break,
        };
        // with the profile missing the session stays and is polled; the panel sync writes the
        // profiles when Onyxscan is selected (as in the desktop app)
        if !matches!(c, Connection::Connected | Connection::ProfileMissing) {
            if pause(&mut stop, opts.retry).await {
                break;
            }
            continue;
        }
        loop {
            if stopped(&stop) {
                break 'connect;
            }
            match core.button_pressed().await {
                Ok(true) => on_button(hub).await,
                Ok(false) => {
                    core.sync_panel().await;
                    if pause(&mut stop, opts.poll).await {
                        break 'connect;
                    }
                }
                // the session is gone: connect again
                Err(_) => continue 'connect,
            }
        }
    }
    core.log().info("service: stopping, closing the session");
    core.shutdown().await;
}

/// Logs once that profiles which ask where to save after the scan (a choice of the desktop
/// app's windows) save to their own targets here: there is no window to ask in.
fn note_asking(core: &Core) {
    let asking = core
        .settings()
        .profiles
        .iter()
        .filter(|p| p.ask_targets && !p.automatic)
        .count();
    if asking > 0 {
        core.log().info(format!(
            "service: {asking} profiles ask where to save after the scan; without a window they \
             save to their own targets"
        ));
    }
}

/// The Scan button was pressed: scan with the profile chosen on the panel and save at once (see
/// [`Hub::scan`]). A scan that stopped early saves the pages that arrived; what cannot be saved
/// where the profile says goes into the fallback folder ([`Fallback`]).
pub async fn on_button(hub: &Hub) {
    let _ = hub.scan(Job::Button, Source::Button).await;
}

/// Saves the pages a scan could not save where its profile says into the fallback folder, with
/// the profile's format and naming; the pages are never kept in memory afterwards.
pub struct Fallback {
    pub folder: PathBuf,
}

impl Keep for Fallback {
    fn keep<'a>(
        &'a self,
        core: &'a Core,
        unsaved: ScanResult,
        profile: &'a Profile,
    ) -> KeepFuture<'a> {
        Box::pin(async move {
            let ids: Vec<u64> = unsaved.pages.iter().map(|p| p.id).collect();
            let order: Vec<(u64, u16)> = unsaved.pages.iter().map(|p| (p.id, p.rotate)).collect();
            let saved = save_fallback(core, &self.folder, &order, profile).await;
            core.discard(&ids);
            saved
        })
    }
}

/// Saves `order` into `folder` with `profile`'s format and naming.
async fn save_fallback(
    core: &Core,
    folder: &Path,
    order: &[(u64, u16)],
    profile: &Profile,
) -> Vec<Saved> {
    core.log().warn(format!(
        "service: {} pages could not be saved where the profile says; saving them into \"{}\"",
        order.len(),
        folder_name(folder)
    ));
    let mut there = profile.clone();
    // only the fallback folder: not the profile's other folders, not Paperless-ngx
    there.targets.clear();
    there.folder = folder.to_path_buf();
    there.destination = Destination::Folder;
    core.log().protect_path(folder);
    match core.save_parts_as(order, None, &there).await {
        Ok(done) if done.error.is_none() => done.parts,
        Ok(done) => {
            core.log().error(format!(
                "service: {} pages are lost, the fallback folder failed too",
                order.len() - done.done.len()
            ));
            done.parts
        }
        Err(_) => {
            core.log().error(format!(
                "service: {} pages are lost, the fallback folder failed too",
                order.len()
            ));
            Vec::new()
        }
    }
}
