//! The service loop: keep the scanner connected, wait for its Scan button, scan with the profile
//! chosen on the panel and save right away, as the desktop app does with "save right away".
//!
//! Nothing here asks anyone: a scan that cannot be saved where its profile says goes into the
//! fallback folder ([`Fallback`]), and a lost connection is opened again, for as long as the
//! service runs.
//!
//! Text recognition and saving go on behind (see [`Hub::save_behind`]): the next stack is scanned as
//! soon as its paper is in, up to a few scans ahead.
//!
//! A profile that scans as soon as paper is in the feeder starts without the button; one that
//! continues scanning holds its pages until no new scan came for the timeout in the settings (or
//! the service stops), then saves them as one document (see [`lectoscan_app::feeder`]).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use lectoscan_app::core::{Connection, Core, Poll, Saved, ScanResult};
use lectoscan_app::diag::folder_name;
use lectoscan_app::feeder::{self, Collecting};
use lectoscan_app::profiles::{Destination, Profile};
use lectoscan_automation::hub::{KeepFuture, Kept, Rescued};
use lectoscan_automation::{Hub, Job, Keep, Source};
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
            poll: lectoscan_net::DEFAULT_POLL,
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
/// the button ends at once. Scans go through `hub`, which tells the API and MQTT. Meanwhile saves
/// what an earlier run had not (see [`rescue`]) and sends again what a place did not take (see
/// [`Core::send_unsent`]); what is left of that waits on the disk for the next start.
pub async fn run(hub: &Arc<Hub>, stop: watch::Receiver<bool>, opts: &Options) {
    let work = async {
        tokio::join!(
            rescue(hub, stop.clone()),
            scans(hub, stop.clone(), opts),
            retry_held(hub, stop.clone())
        );
        if hub.saving() > 0 {
            hub.core().log().info(format!(
                "service: stopping, {} scans are saved first",
                hub.saving()
            ));
        }
        hub.finish().await;
        // the last scans may have found no room either
        hub.retry_held().await;
        if hub.held() > 0 {
            hub.core().log().error(format!(
                "service: {} pages could be saved nowhere and are lost",
                hub.held()
            ));
        }
    };
    tokio::select! {
        () = work => {}
        () = hub.core().send_unsent() => {}
    }
    hub.core()
        .log()
        .info("service: stopping, closing the session");
    hub.core().shutdown().await;
}

/// Pages only this program has are tried again every minute.
async fn retry_held(hub: &Hub, mut stop: watch::Receiver<bool>) {
    while !pause(&mut stop, HELD_EVERY).await {
        hub.retry_held().await;
    }
}

const HELD_EVERY: Duration = Duration::from_secs(60);

/// Saves the scans that were not saved when the service ended before (a crash, a power cut), each
/// with its profile as if it came now, also those somebody wanted to look at first.
async fn rescue(hub: &Hub, stop: watch::Receiver<bool>) {
    let core = hub.core();
    let mut r = Rescued::default();
    while !stopped(&stop) {
        let c = core.clone();
        let next = tokio::task::spawn_blocking(move || c.rescue_next()).await;
        let Ok(Some(scan)) = next else { break };
        let ids: Vec<u64> = scan.pages.iter().map(|p| p.id).collect();
        r.cut |= scan.error.is_some();
        let o = hub.save_scan(scan, Source::Rescue).await;
        // what could not be saved waits on the disk again
        if o.documents.is_empty() {
            r.left += ids.len();
        } else {
            r.saved += ids.len();
        }
        hub.set_rescued(r);
    }
    core.rescue_done();
    let info = core.rescue_info();
    let left = info.pages;
    if left > 0 && !stopped(&stop) {
        r.left += left;
        r.cut |= info.cut;
        hub.set_rescued(r);
        core.log().error(format!(
            "service: {left} pages of an earlier run stay in the folder \"{}\": Lectoscan ended \
             each time it saved them",
            lectoscan_app::rescue::DIR
        ));
    }
}

/// The loop for the scanner.
async fn scans(hub: &Arc<Hub>, mut stop: watch::Receiver<bool>, opts: &Options) {
    let core = hub.core();
    note_asking(core);
    let mut held: Option<Held> = None;
    'connect: while !stopped(&stop) {
        finish_due(hub, &mut held).await;
        let c = tokio::select! {
            c = core.connect() => c,
            () = stop_asked(&mut stop) => break,
        };
        // with the profile missing the session stays and is polled; the panel sync writes the
        // profiles when Lectoscan is selected (as in the desktop app)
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
            match core.poll().await {
                Ok(Poll::Button) => {
                    if let Ok(r) = hub.scan_only(Job::Button, Source::Button).await {
                        let saved = keep_or_save(hub, r, Source::Button, &mut held);
                        core.while_watching(saved).await;
                    }
                }
                Ok(Poll::Paper) => core.while_watching(on_paper(hub, &mut held)).await,
                Ok(Poll::Idle) => {
                    finish_due(hub, &mut held).await;
                    core.sync_panel().await;
                    if pause(&mut stop, opts.poll.min(core.poll_pause())).await {
                        break 'connect;
                    }
                }
                // the session is gone: connect again
                Err(_) => continue 'connect,
            }
        }
    }
    // the pages held for more are never lost
    if let Some(h) = held.take() {
        core.log()
            .info("service: stopping, saving the document collected so far");
        finish(hub, h).await;
    }
}

/// A document collected with "Continue scanning", waiting for more paper.
struct Held {
    collecting: Collecting,
    result: ScanResult,
    /// What started its first scan.
    source: Source,
}

/// Paper was put into the feeder: scans with the active profile when it scans as soon as paper
/// is in, unless a document of another profile waits for more paper.
async fn on_paper(hub: &Arc<Hub>, held: &mut Option<Held>) {
    let core = hub.core();
    let Some(profile) = core.paper_profile() else {
        return;
    };
    if held
        .as_ref()
        .is_some_and(|h| h.collecting.profile != profile.id)
    {
        core.log().info(
            "service: paper in the feeder, not scanning: a document of another profile waits \
             for more paper",
        );
        return;
    }
    if let Ok(r) = hub.scan_only(Job::Paper, Source::Paper).await {
        keep_or_save(hub, r, Source::Paper, held).await;
    }
}

/// A scan from the button or the feeder ended: its pages are saved right away, behind the next
/// scan, or held for more when its profile continues scanning. A document of another profile held so far is saved
/// first.
async fn keep_or_save(hub: &Arc<Hub>, result: ScanResult, source: Source, held: &mut Option<Held>) {
    let core = hub.core();
    if held
        .as_ref()
        .is_some_and(|h| h.collecting.profile != result.profile)
        && let Some(h) = held.take()
    {
        finish(hub, h).await;
    }
    let (profile, _) = core.bound_profile(&result.profile);
    if !profile.continue_scanning || (result.pages.is_empty() && held.is_none()) {
        hub.save_behind(result, source).await;
        return;
    }
    let now = Instant::now();
    let h = match held.take() {
        Some(mut h) => {
            feeder::append(&mut h.result, result);
            h.collecting.more(now);
            h
        }
        None => Held {
            collecting: Collecting::new(&result.profile, now),
            result,
            source,
        },
    };
    let s = core.settings();
    core.log().info(format!(
        "service: continue scanning, {} pages held; insert more paper{}; {}",
        h.result.pages.len(),
        if profile.scan_on_paper {
            ""
        } else {
            " and press Scan"
        },
        match feeder::continue_timeout(&s) {
            Some(t) => format!("saved after {} s without a new scan", t.as_secs()),
            None => "saved when the service stops".to_owned(),
        }
    ));
    *held = Some(h);
}

/// Saves the held document once no new scan came for the timeout in the settings.
async fn finish_due(hub: &Arc<Hub>, held: &mut Option<Held>) {
    let timeout = feeder::continue_timeout(&hub.core().settings());
    if held
        .as_ref()
        .is_some_and(|h| h.collecting.due(Instant::now(), timeout))
        && let Some(h) = held.take()
    {
        hub.core()
            .log()
            .info("service: continue scanning, no new scan in time: saving the document");
        finish(hub, h).await;
    }
}

/// Saves a collected document as one, as a single scan's pages would be.
async fn finish(hub: &Arc<Hub>, h: Held) {
    let mut result = h.result;
    // the document is complete: a message of one of its scans (an empty feeder) is not its own
    if !result.pages.is_empty() {
        result.error = None;
    }
    hub.save_behind(result, h.source).await;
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
pub async fn on_button(hub: &Arc<Hub>) {
    let _ = hub.scan(Job::Button, Source::Button).await;
}

/// Saves the pages a scan could not save where its profile says into the fallback folder, with
/// the profile's format and naming (or the name chosen). What that folder does not take either is
/// given back.
pub struct Fallback {
    pub folder: PathBuf,
}

impl Keep for Fallback {
    fn keep<'a>(
        &'a self,
        core: &'a Core,
        unsaved: ScanResult,
        name: Option<&'a str>,
        profile: &'a Profile,
    ) -> KeepFuture<'a> {
        Box::pin(async move {
            let order: Vec<(u64, u16)> = unsaved.pages.iter().map(|p| (p.id, p.rotate)).collect();
            let (saved, done) = save_fallback(core, &self.folder, &order, name, profile).await;
            core.discard(&done);
            let mut left: Vec<u64> = order.iter().map(|(id, _)| *id).collect();
            left.retain(|id| !done.contains(id));
            Kept { saved, left }
        })
    }

    fn also_waiting(&self) -> bool {
        true
    }
}

/// Saves `order` into `folder` with `profile`'s format and naming; the documents and their pages.
async fn save_fallback(
    core: &Core,
    folder: &Path,
    order: &[(u64, u16)],
    name: Option<&str>,
    profile: &Profile,
) -> (Vec<Saved>, Vec<u64>) {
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
    match core.save_parts_instead(order, name, &there).await {
        Ok(done) if done.error.is_none() => (done.parts, done.done),
        Ok(done) => {
            core.log().error(format!(
                "service: {} pages are not saved, the fallback folder failed too",
                order.len() - done.done.len()
            ));
            (done.parts, done.done)
        }
        Err(_) => {
            core.log().error(format!(
                "service: {} pages are not saved, the fallback folder failed too",
                order.len()
            ));
            (Vec::new(), Vec::new())
        }
    }
}
