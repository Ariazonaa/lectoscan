//! The service loop: keep the scanner connected, wait for its Scan button, scan with the profile
//! chosen on the panel and save right away, as the desktop app does with "save right away".
//!
//! Nothing here asks anyone: a scan that cannot be saved where its profile says goes into the
//! fallback folder, and a lost connection is opened again, for as long as the service runs.

use std::path::PathBuf;
use std::time::Duration;

use onyxscan_app::core::{Connection, Core, save_order};
use onyxscan_app::diag::folder_name;
use onyxscan_app::profiles::Destination;
use onyxscan_net::Trigger;
use tokio::sync::watch;

/// How the loop runs.
#[derive(Debug, Clone)]
pub struct Options {
    /// Where scans go that cannot be saved where their profile says.
    pub fallback: PathBuf,
    /// Pause before the next try while the scanner is not reachable.
    pub retry: Duration,
    /// Pause between two looks at the Scan button.
    pub poll: Duration,
}

impl Options {
    /// The desktop app's timing, with `fallback` as the folder for unsaved scans.
    pub fn new(fallback: PathBuf) -> Options {
        Options {
            fallback,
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
/// the button ends at once.
pub async fn run(core: &Core, mut stop: watch::Receiver<bool>, opts: &Options) {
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
                Ok(true) => on_button(core, opts).await,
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

/// The Scan button was pressed: scan with the profile chosen on the panel and save at once. A
/// scan that stopped early saves the pages that arrived. What cannot be saved where the profile
/// says goes into the fallback folder; the pages are never kept in memory afterwards.
pub async fn on_button(core: &Core, opts: &Options) {
    let result = core.scan(Trigger::Button).await;
    let ids: Vec<u64> = result.pages.iter().map(|p| p.id).collect();
    if result.pages.is_empty() {
        // the core has logged why (empty feeder, jam, connection)
        return;
    }
    if result.error.is_some() {
        core.log().warn(format!(
            "service: the scan stopped early, saving the {} pages that arrived",
            result.pages.len()
        ));
    }
    let (profile, gone) = core.bound_profile(&result.profile);
    if gone {
        core.log()
            .warn("service: the scan's profile is gone, saving with the active one");
    }
    // blank back sides stay out and the stack is split as the profile says, as in the windows
    let order = save_order(&result.pages, profile.drop_blank);
    let unsaved: Vec<(u64, u16)> = match core.save_parts_as(&order, None, &profile).await {
        Ok(done) if done.error.is_none() => Vec::new(),
        Ok(done) => order
            .iter()
            .filter(|(id, _)| !done.done.contains(id))
            .copied()
            .collect(),
        Err(_) => order,
    };
    if !unsaved.is_empty() {
        save_fallback(core, opts, &unsaved, &profile).await;
    }
    core.discard(&ids);
}

/// Saves `order` into the fallback folder with `profile`'s format and naming.
async fn save_fallback(
    core: &Core,
    opts: &Options,
    order: &[(u64, u16)],
    profile: &onyxscan_app::profiles::Profile,
) {
    core.log().warn(format!(
        "service: {} pages could not be saved where the profile says; saving them into \"{}\"",
        order.len(),
        folder_name(&opts.fallback)
    ));
    let mut there = profile.clone();
    there.folder = opts.fallback.clone();
    there.destination = Destination::Folder;
    core.log().protect_path(&opts.fallback);
    match core.save_parts_as(order, None, &there).await {
        Ok(done) if done.error.is_none() => {}
        Ok(done) => core.log().error(format!(
            "service: {} pages are lost, the fallback folder failed too",
            order.len() - done.done.len()
        )),
        Err(_) => core.log().error(format!(
            "service: {} pages are lost, the fallback folder failed too",
            order.len()
        )),
    }
}
