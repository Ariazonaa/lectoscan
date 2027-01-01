//! What the API and MQTT share with the host (the service or the desktop app): the events, the
//! status, the profiles, and scanning with a profile and saving right away.

use std::collections::BTreeSet;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Weak};

use lectoscan_app::core::{
    Connection, Core, PageInfo, Saved, ScanBy, ScanProgress, ScanResult, save_order,
};
use lectoscan_app::history::{self, Entry};
use lectoscan_app::i18n::t;
use lectoscan_app::profiles::{Destination, Profile};
use lectoscan_net::Stop;
use serde::Serialize;
use tokio::sync::{Semaphore, broadcast, oneshot, watch};

/// How many scans may wait to be saved behind the one that is being saved. Their pages are in
/// memory; one more scan waits until there is room, as every scan did before.
pub const MOST_WAITING: usize = 2;

/// What started a scan.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// The scanner's Scan button.
    Button,
    /// Paper put into the feeder, with a profile that scans as soon as paper is in.
    Paper,
    /// The local API (a script).
    Api,
    /// MQTT (a Home Assistant button).
    Mqtt,
    /// The desktop app's window.
    App,
    /// The service's web interface.
    Web,
    /// Pages that were not saved yet when the service ended, saved at its next start.
    Rescue,
}

/// A saved document as the API and MQTT tell it: never its text, never the file's content.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Document {
    /// Its entry in the list of recently saved documents.
    pub id: u64,
    /// The (first) file's name, or the title for a PDF sent to Paperless-ngx only.
    pub name: String,
    pub pages: usize,
    /// When it was saved (ISO 8601, UTC).
    pub time: String,
    /// The name of the profile it was saved with.
    pub profile: String,
    pub destination: Destination,
    /// Its files on this computer (none for a PDF sent to Paperless-ngx only), the copies in the
    /// profile's other folders after the main folder's.
    pub files: Vec<String>,
    /// The task Paperless-ngx consumes it with.
    pub paperless_task: Option<String>,
    /// Where it lies on the WebDAV server, below the profile's address (the first of several
    /// JPEGs).
    pub webdav: Option<String>,
    /// Where it lies in the S3 bucket (the first of several JPEGs).
    pub s3: Option<String>,
}

impl From<&Entry> for Document {
    fn from(e: &Entry) -> Document {
        let first = e.files.first();
        Document {
            id: e.id,
            name: first
                .and_then(|f| f.file_name())
                .map_or_else(|| e.title.clone(), |n| n.to_string_lossy().into_owned()),
            pages: e.pages,
            time: crate::iso_time(e.time),
            profile: e.profile_name.clone(),
            destination: e.destination,
            // the copies in the profile's other folders too
            files: e
                .files
                .iter()
                .chain(&e.copies)
                .map(|f| f.display().to_string())
                .collect(),
            paperless_task: e.paperless_task.clone(),
            webdav: e.webdav.clone(),
            s3: e.s3.clone(),
        }
    }
}

/// What happened, for the API's event stream and MQTT.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    /// The scanner feeds.
    ScanStarted { profile: String, source: Source },
    /// The scanner is done; `done` of `total` pages are prepared.
    Page { done: usize, total: usize },
    /// A document was saved (each document of a split scan on its own).
    Saved(Document),
    /// A scan brought no pages, stopped early, or could not be saved where its profile says.
    ScanFailed {
        profile: String,
        source: Source,
        /// Why, in the user's language.
        message: String,
    },
    /// A scan from the button, the API or MQTT is over (saved or not).
    ScanFinished {
        profile: String,
        source: Source,
        pages: usize,
        documents: usize,
    },
}

impl Event {
    /// The event's name in the event stream (`event:` line).
    pub fn name(&self) -> &'static str {
        match self {
            Event::ScanStarted { .. } => "scan_started",
            Event::Page { .. } => "page",
            Event::Saved(_) => "saved",
            Event::ScanFailed { .. } => "scan_failed",
            Event::ScanFinished { .. } => "scan_finished",
        }
    }
}

/// The scanner's state as scripts see it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Status {
    /// `connected`, `profile_missing`, `not_paired`, `not_selected`, `busy`, `not_found`,
    /// `failed`, or `searching` before the first try.
    pub connection: &'static str,
    /// Lectoscan can scan (a session is open).
    pub connected: bool,
    pub scanning: bool,
    /// Paper in the feeder, as the last look said; `None` before the first.
    pub paper: Option<bool>,
    /// The active profile's name (the Scan button uses it unless the panel chooses another).
    pub profile: String,
    /// The document saved last.
    pub last_scan: Option<Document>,
    /// Pages the scanner has scanned since it was new, as last read from it (when Lectoscan
    /// connected and after each scan); `None` before the first read.
    pub pages_total: Option<u32>,
    pub version: &'static str,
}

/// A profile as scripts see it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProfileView {
    pub id: String,
    pub name: String,
    pub active: bool,
    /// The automatic profile (picks a profile per document).
    pub automatic: bool,
}

/// What saving one document did, for the answer to a scan request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SavedDoc {
    /// The file (the first of several JPEGs); `None` for a PDF sent to Paperless-ngx only.
    pub file: Option<String>,
    pub paperless_task: Option<String>,
    /// Where it lies on the WebDAV server, below the profile's address (the first of several
    /// JPEGs).
    pub webdav: Option<String>,
    /// Where it lies in the S3 bucket (the first of several JPEGs).
    pub s3: Option<String>,
    /// Sent to Paperless-ngx or why not, a receipt read and so on (user's language).
    pub note: Option<String>,
}

impl From<&Saved> for SavedDoc {
    fn from(s: &Saved) -> SavedDoc {
        SavedDoc {
            file: s.path.as_ref().map(|p| p.display().to_string()),
            paperless_task: s.paperless_task.clone(),
            webdav: s.webdav.first().cloned(),
            s3: s.s3.first().cloned(),
            note: s.note(),
        }
    }
}

/// What a scan with a profile did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Outcome {
    /// The name of the profile it was made with.
    pub profile: String,
    /// The pages that arrived.
    pub pages: usize,
    /// The documents saved (where the profile says, or where the host kept them).
    pub documents: Vec<SavedDoc>,
    /// Why the scan brought nothing, stopped early or was not saved where the profile says.
    pub error: Option<String>,
}

/// Why a scan was not started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refused {
    /// A scan runs already.
    Busy,
    /// There is no such profile.
    UnknownProfile,
    /// Lectoscan is ending (see [`Hub::finish`]).
    Ending,
}

impl Refused {
    /// What to say, in the user's language.
    pub fn message(&self) -> String {
        match self {
            Refused::Busy => t("error.scan_running"),
            Refused::UnknownProfile => t("automation.unknown_profile"),
            Refused::Ending => t("automation.ending"),
        }
    }
}

/// What to scan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Job {
    /// The Scan button was pressed: the profile chosen on the panel (or the active one).
    Button,
    /// Paper was put into the feeder: the active profile (see `Core::paper_profile`).
    Paper,
    /// The profile with this id.
    Profile(String),
}

/// What became of the pages given to [`Keep::keep`].
#[derive(Default)]
pub struct Kept {
    pub saved: Vec<Saved>,
    /// The pages it could do nothing with; the core still holds them.
    pub left: Vec<u64>,
}

/// What [`Keep::keep`] returns.
pub type KeepFuture<'a> = Pin<Box<dyn Future<Output = Kept> + Send + 'a>>;

/// Takes back pages that could be saved nowhere (see [`Hub::save_pages`]).
pub type Left<'a> = &'a (dyn Fn(ScanResult) + Send + Sync);

/// What the host does with pages that could not be saved where their profile says: the service
/// saves them into its fallback folder, the desktop app hands them to its main window. A scan is
/// never lost.
pub trait Keep: Send + Sync {
    /// Takes `unsaved.pages` (held by the core, in the order and with the turns to save) of a scan
    /// made with `profile`, to be called `name` when one was chosen; returns what it saved. It owns
    /// the pages from now on and discards them when they are no longer needed, but for those it
    /// gives back.
    fn keep<'a>(
        &'a self,
        core: &'a Core,
        unsaved: ScanResult,
        name: Option<&'a str>,
        profile: &'a Profile,
    ) -> KeepFuture<'a>;

    /// Whether [`keep`](Self::keep) is asked too for pages no place took but which the core keeps
    /// as a finished document to send again (see `Core::with_outbox`): the service puts a copy
    /// into its fallback folder, as it does without that. They are safe either way.
    fn also_waiting(&self) -> bool {
        false
    }
}

/// Forgets unsaved pages (tests).
pub struct Forget;

impl Keep for Forget {
    fn keep<'a>(
        &'a self,
        core: &'a Core,
        unsaved: ScanResult,
        _name: Option<&'a str>,
        _profile: &'a Profile,
    ) -> KeepFuture<'a> {
        let ids: Vec<u64> = unsaved.pages.iter().map(|p| p.id).collect();
        core.log().warn(format!(
            "automation: {} pages could not be saved and are dropped",
            ids.len()
        ));
        core.discard(&ids);
        Box::pin(async { Kept::default() })
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// The name of a connection state, as [`Status::connection`] gives it.
pub fn connection_name(c: Option<&Connection>) -> &'static str {
    match c {
        None => "searching",
        Some(Connection::Connected) => "connected",
        Some(Connection::ProfileMissing) => "profile_missing",
        Some(Connection::NotPaired) => "not_paired",
        Some(Connection::NotSelected) => "not_selected",
        Some(Connection::Busy) => "busy",
        Some(Connection::NotFound) => "not_found",
        Some(Connection::Failed(_)) => "failed",
    }
}

/// A place in the order in which scans are saved (see [`Hub::turn`]). The next one's comes when
/// this is dropped.
pub struct Turn {
    before: Option<oneshot::Receiver<()>>,
    _over: oneshot::Sender<()>,
}

impl Turn {
    /// Waits until everything before it is saved.
    pub async fn come(&mut self) {
        if let Some(before) = &mut self.before {
            // nothing is ever sent: its end is what counts
            let _ = before.await;
        }
        self.before = None;
    }
}

/// Counts a scan for [`Hub::is_scanning`].
struct Scanning<'a>(&'a AtomicUsize);

impl Drop for Scanning<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// The automation's link to the app's core. Share it as `Arc<Hub>`.
pub struct Hub {
    core: Arc<Core>,
    events: broadcast::Sender<Event>,
    /// The ids in the list of recently saved documents already told.
    seen: Mutex<BTreeSet<u64>>,
    keep: Arc<dyn Keep>,
    rescued: Mutex<Rescued>,
    /// Ends with the turn given last.
    last_turn: Mutex<Option<oneshot::Receiver<()>>>,
    /// Room for scans that are saved behind (see [`Hub::behind`]).
    room: Arc<Semaphore>,
    scanning: AtomicUsize,
    /// Scans from the API and MQTT that are not saved yet.
    jobs: watch::Sender<usize>,
    /// Pages that could be saved nowhere and are not on the disk either (see
    /// [`Hub::retry_held`]).
    held: Mutex<Vec<(ScanResult, Source)>>,
    /// No more scans are begun (see [`Hub::finish`]).
    ending: AtomicBool,
    /// The scans that can be cancelled, each with its number: one, and for a moment those refused
    /// because it runs.
    running: Mutex<Vec<(u64, Stop)>>,
    last_running: AtomicU64,
}

/// A scan that can be cancelled while this is there (see [`Hub::cancel`]).
pub struct Cancellable {
    hub: Weak<Hub>,
    id: u64,
    stop: Stop,
}

impl Cancellable {
    /// What ends the scan.
    pub fn stop(&self) -> &Stop {
        &self.stop
    }

    /// The scanner is done: there is nothing left to cancel.
    pub fn over(&self) {
        if let Some(hub) = self.hub.upgrade() {
            lock(&hub.running).retain(|(id, _)| *id != self.id);
        }
    }
}

impl Drop for Cancellable {
    fn drop(&mut self) {
        self.over();
    }
}

/// The scan that can be cancelled now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct CanCancel {
    /// Its number for [`Hub::cancel`].
    pub id: u64,
    /// Somebody did already: it ends soon.
    pub asked: bool,
    /// It only waits for another sheet: cancelling finishes it, nothing is missing then.
    pub finish: bool,
    /// The scanner feeds by itself and cannot be stopped: the rest of the stack still comes, so
    /// that no page is lost.
    pub runs_out: bool,
}

/// Counts a scan until it is saved (see [`Hub::all_saved`]).
struct Unsaved<'a>(&'a watch::Sender<usize>);

impl<'a> Unsaved<'a> {
    fn new(jobs: &'a watch::Sender<usize>) -> Unsaved<'a> {
        jobs.send_modify(|n| *n += 1);
        Unsaved(jobs)
    }
}

impl Drop for Unsaved<'_> {
    fn drop(&mut self) {
        self.0.send_modify(|n| *n -= 1);
    }
}

/// Pages an earlier run had not saved.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Rescued {
    /// Saved at this start.
    pub saved: usize,
    /// Kept on the disk: they could not be saved, or Lectoscan crashed with them.
    pub left: usize,
    /// Lectoscan ended in the middle of a scan: sheets may be missing.
    pub cut: bool,
}

impl Hub {
    /// A hub for `core`; `keep` takes the pages a scan could not save.
    pub fn new(core: Arc<Core>, keep: Arc<dyn Keep>) -> Arc<Hub> {
        let seen = core.recent_entries().iter().map(|e| e.id).collect();
        Arc::new(Hub {
            core,
            events: broadcast::channel(256).0,
            seen: Mutex::new(seen),
            keep,
            rescued: Mutex::default(),
            last_turn: Mutex::default(),
            room: Arc::new(Semaphore::new(MOST_WAITING + 1)),
            scanning: AtomicUsize::new(0),
            jobs: watch::Sender::new(0),
            held: Mutex::default(),
            ending: AtomicBool::new(false),
            running: Mutex::default(),
            last_running: AtomicU64::new(0),
        })
    }

    /// A scan begins that is to end with [`stop`](Cancellable::stop): the hub's own, and those the
    /// desktop app makes for its windows.
    pub fn cancellable(self: &Arc<Self>) -> Cancellable {
        let id = self.last_running.fetch_add(1, Ordering::SeqCst) + 1;
        let stop = Stop::default();
        lock(&self.running).push((id, stop.clone()));
        Cancellable {
            hub: Arc::downgrade(self),
            id,
            stop,
        }
    }

    /// The scan through the hub that can be cancelled, from the moment it is asked for until the
    /// scanner is done.
    pub fn can_cancel(&self) -> Option<CanCancel> {
        lock(&self.running).first().map(|(id, stop)| CanCancel {
            id: *id,
            asked: stop.asked(),
            finish: *stop.between().borrow(),
            runs_out: stop.runs_out(),
        })
    }

    /// Cancels the scan with this number: the sheet being read is finished and the pages so far
    /// are saved as those of a scan that stopped early. Returns whether it still ran; no other
    /// scan is touched.
    pub fn cancel(&self, id: u64) -> bool {
        let stop = lock(&self.running)
            .iter()
            .find(|(i, _)| *i == id)
            .map(|(_, s)| s.clone());
        let Some(stop) = stop else { return false };
        if stop.ask() {
            self.core.log().info("the running scan is cancelled");
        }
        true
    }

    /// Waits until every scan is saved, those asked for meanwhile too. From then on scans are
    /// refused: one that begins while the program ends would be cut off.
    pub async fn finish(&self) {
        self.all_saved().await;
        self.ending.store(true, Ordering::SeqCst);
        self.all_saved().await;
    }

    /// The next place in the order of saving. Take it when the scan is over: documents are saved
    /// in the order they were scanned, whoever scanned them, so their numbers count on as if
    /// each had been saved before the next was scanned.
    pub fn turn(&self) -> Turn {
        let (over, next) = oneshot::channel();
        Turn {
            before: lock(&self.last_turn).replace(next),
            _over: over,
        }
    }

    /// Does `work`, which saves a scan, in a task of its own when its turn comes; returns as soon
    /// as there is room for it (see [`MOST_WAITING`]), so the next stack can be scanned. Only one
    /// caller at a time per scan: a scan ends before the next one begins.
    pub async fn behind<W>(self: &Arc<Self>, work: impl FnOnce() -> W)
    where
        W: Future<Output = ()> + Send + 'static,
    {
        let mut turn = self.turn();
        let room = self.room.clone().acquire_owned().await;
        let work = work();
        tokio::spawn(async move {
            let _room = room;
            turn.come().await;
            work.await;
            drop(turn);
        });
    }

    /// Saves a scan as [`save_scan`](Self::save_scan) does, but behind (see
    /// [`behind`](Self::behind)). One without pages is only told, at once.
    pub async fn save_behind(self: &Arc<Self>, result: ScanResult, source: Source) {
        if result.pages.is_empty() {
            self.save_scan(result, source).await;
            return;
        }
        let hub = self.clone();
        self.behind(move || async move {
            hub.save_now(result, None, None, source, None).await;
        })
        .await;
    }

    /// How many scans are saved behind or wait for it.
    pub fn saving(&self) -> usize {
        (MOST_WAITING + 1).saturating_sub(self.room.available_permits())
    }

    /// Waits until every scan that has begun is saved, whoever asked for it.
    pub async fn all_saved(&self) {
        let mut jobs = self.jobs.subscribe();
        loop {
            // a scan of the API takes its turn only when its pages are there
            let _ = jobs.wait_for(|n| *n == 0).await;
            self.turn().come().await;
            let _ = self.room.acquire_many(MOST_WAITING as u32 + 1).await;
            if *jobs.borrow() == 0 {
                return;
            }
        }
    }

    /// Tries again to save the pages that could be saved nowhere and are not on the disk either
    /// (it was full): only this program has them.
    pub async fn retry_held(&self) {
        let held = std::mem::take(&mut *lock(&self.held));
        for (scan, source) in held {
            self.save_scan(scan, source).await;
        }
    }

    /// How many pages wait for that.
    pub fn held(&self) -> usize {
        lock(&self.held).iter().map(|(r, _)| r.pages.len()).sum()
    }

    /// Whether a scan that came through the hub runs, its pages being prepared included.
    pub fn is_scanning(&self) -> bool {
        self.scanning.load(Ordering::SeqCst) > 0
    }

    /// What became of the pages an earlier run had not saved, until somebody has read it.
    pub fn rescued(&self) -> Rescued {
        *self.rescued.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn set_rescued(&self, r: Rescued) {
        *self.rescued.lock().unwrap_or_else(|p| p.into_inner()) = r;
    }

    /// Lets the core tell the hub about every document saved (see [`history_changed`]). The
    /// desktop app has its own listener and calls [`history_changed`] from there instead.
    ///
    /// [`history_changed`]: Self::history_changed
    pub fn follow_history(self: &Arc<Self>) {
        let hub = Arc::downgrade(self);
        self.core.on_history_change(move || {
            if let Some(h) = hub.upgrade() {
                h.history_changed();
            }
        });
    }

    pub fn core(&self) -> &Arc<Core> {
        &self.core
    }

    /// Every event from now on. A listener that falls behind by more than 256 events misses
    /// the oldest.
    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.events.subscribe()
    }

    /// Tells every listener (none listening is fine).
    pub fn emit(&self, e: Event) {
        let _ = self.events.send(e);
    }

    /// The list of recently saved documents changed: tells each document new in it, oldest
    /// first.
    pub fn history_changed(&self) {
        let entries = self.core.recent_entries();
        let new: Vec<&Entry> = {
            let mut seen = lock(&self.seen);
            let new = entries.iter().filter(|e| !seen.contains(&e.id)).collect();
            *seen = entries.iter().map(|e| e.id).collect();
            new
        };
        for e in new.into_iter().rev() {
            self.emit(Event::Saved(Document::from(e)));
        }
    }

    /// The scanner's state now.
    pub fn status(&self) -> Status {
        let s = self.core.settings();
        let last = self.core.last_connection();
        Status {
            connection: connection_name(last.as_ref()),
            connected: matches!(
                last,
                Some(Connection::Connected | Connection::ProfileMissing)
            ),
            scanning: self.core.is_scanning(),
            paper: self.core.paper_loaded(),
            profile: s.active().map(|p| p.name.clone()).unwrap_or_default(),
            last_scan: self.core.recent_entries().first().map(Document::from),
            pages_total: self.core.counters().map(|c| c.total),
            version: env!("CARGO_PKG_VERSION"),
        }
    }

    /// The profiles in the order shown.
    pub fn profiles(&self) -> Vec<ProfileView> {
        let s = self.core.settings();
        s.profiles
            .iter()
            .map(|p| ProfileView {
                id: p.id.clone(),
                name: p.name.clone(),
                active: p.id == s.profile,
                automatic: p.automatic,
            })
            .collect()
    }

    /// The profile `key` names: its id, else its name (case ignored); an empty key is the
    /// active profile.
    pub fn find_profile(&self, key: &str) -> Option<Profile> {
        let s = self.core.settings();
        let key = key.trim();
        if key.is_empty() {
            return s.active().cloned();
        }
        s.profiles
            .iter()
            .find(|p| p.id == key)
            .or_else(|| {
                s.profiles
                    .iter()
                    .find(|p| p.name.trim().to_lowercase() == key.to_lowercase())
            })
            .cloned()
    }

    /// The recently saved documents, newest first (looks on the disk whether their files are
    /// there).
    pub fn recent(&self) -> Vec<history::View> {
        self.core.recent()
    }

    /// Scans and saves right away, as the panel's Scan button does with "save right away": the
    /// documents go where the profile says; what cannot be saved there goes to the host's
    /// [`Keep`]. Tells [`Event::ScanStarted`], [`Event::Page`], [`Event::ScanFailed`] and
    /// [`Event::ScanFinished`] (the documents saved come through [`history_changed`]).
    ///
    /// [`history_changed`]: Self::history_changed
    pub async fn scan(self: &Arc<Self>, job: Job, source: Source) -> Result<Outcome, Refused> {
        let _unsaved = Unsaved::new(&self.jobs);
        // looked at after the scan counts: `finish` waits for it or it is refused
        if self.ending.load(Ordering::SeqCst) {
            return Err(Refused::Ending);
        }
        let result = self.scan_only(job, source).await?;
        Ok(self.save_scan(result, source).await)
    }

    /// Scans as [`scan`](Self::scan) does, telling [`Event::ScanStarted`] and [`Event::Page`],
    /// but keeps the pages (held by the core) instead of saving them: for "Continue scanning",
    /// where several scans become one document. Hand them to [`save_scan`](Self::save_scan).
    /// It can be cancelled meanwhile (see [`cancel`](Self::cancel)).
    pub async fn scan_only(
        self: &Arc<Self>,
        job: Job,
        source: Source,
    ) -> Result<ScanResult, Refused> {
        self.scanning.fetch_add(1, Ordering::SeqCst);
        let _scanning = Scanning(&self.scanning);
        let (by, name) = match job {
            // the profile is known once the scanner is reached (the button follows the panel)
            Job::Button => (ScanBy::Button, None),
            Job::Paper => (ScanBy::Paper, None),
            Job::Profile(id) => {
                let Some(name) = self
                    .core
                    .settings()
                    .profiles
                    .iter()
                    .find(|p| p.id == id)
                    .map(|p| p.name.clone())
                else {
                    return Err(Refused::UnknownProfile);
                };
                if self.core.is_scanning() {
                    return Err(Refused::Busy);
                }
                (ScanBy::Profile(id), Some(name))
            }
        };
        let running = Arc::new(self.cancellable());
        let stop = running.stop.clone();
        let core = self.core.clone();
        let started = move || Event::ScanStarted {
            profile: name.clone().unwrap_or_else(|| {
                let s = core.settings();
                s.active().map(|p| p.name.clone()).unwrap_or_default()
            }),
            source,
        };
        let told = Arc::new(AtomicBool::new(false));
        let (events, start, tell) = (self.events.clone(), started.clone(), told.clone());
        let fed = running.clone();
        let progress = move |p: ScanProgress| {
            let e = match p {
                // once more after a wait for another sheet: it is the same scan
                ScanProgress::Scanning if tell.swap(true, Ordering::SeqCst) => return,
                ScanProgress::Scanning => start(),
                ScanProgress::Between => return,
                ScanProgress::Preparing { done, total } => {
                    fed.over();
                    Event::Page { done, total }
                }
            };
            let _ = events.send(e);
        };
        let result = self.core.scan_until(by, &stop, progress).await;
        running.over();
        let result = result.ok_or(Refused::UnknownProfile)?;
        // nobody is told of a failure then: without its start the end would be taken for that of
        // the scan before
        if result.cancelled && !told.load(Ordering::SeqCst) {
            self.emit(started());
        }
        Ok(result)
    }

    /// Saves the pages of `result` with its profile right away, as [`scan`](Self::scan) does;
    /// tells [`Event::ScanFailed`] and [`Event::ScanFinished`].
    pub async fn save_scan(&self, result: ScanResult, source: Source) -> Outcome {
        self.save_pages(result, None, None, source, None).await
    }

    /// Like [`save_scan`](Self::save_scan), with the pages somebody chose: `order` (id and
    /// clockwise turn; `None`: all but the blank ones the profile leaves out) under `name`
    /// (`None`: as the profile's pattern says). The pages of `result` not in `order` are
    /// forgotten. Pages that could be saved nowhere go to `left`, still held by the core; without
    /// it they wait on the disk for the next start (see [`Core::leave_for_rescue`]). Waits for its
    /// turn (see [`turn`](Self::turn)).
    pub async fn save_pages(
        &self,
        result: ScanResult,
        order: Option<Vec<(u64, u16)>>,
        name: Option<&str>,
        source: Source,
        left: Option<Left<'_>>,
    ) -> Outcome {
        // nothing to save: told at once
        let mut turn = (!result.pages.is_empty()).then(|| self.turn());
        if let Some(t) = &mut turn {
            t.come().await;
        }
        let outcome = self.save_now(result, order, name, source, left).await;
        drop(turn);
        outcome
    }

    async fn save_now(
        &self,
        result: ScanResult,
        order: Option<Vec<(u64, u16)>>,
        name: Option<&str>,
        source: Source,
        left: Option<Left<'_>>,
    ) -> Outcome {
        let core = &self.core;
        let (profile, gone) = core.bound_profile(&result.profile);
        let mut outcome = Outcome {
            profile: profile.name.clone(),
            pages: result.pages.len(),
            documents: Vec::new(),
            error: result.error.clone(),
        };
        if result.pages.is_empty() {
            // the core has logged why (empty feeder, jam, connection)
            let message = result
                .error
                .clone()
                .unwrap_or_else(|| t("automation.no_pages"));
            if result.cancelled {
                // as somebody wanted it: only who asked for the scan is told
                outcome.error = Some(t("scan.cancelled"));
                self.finished(&outcome, source);
                return outcome;
            }
            outcome.error = Some(message.clone());
            self.emit(Event::ScanFailed {
                profile: profile.name.clone(),
                source,
                message,
            });
            self.finished(&outcome, source);
            return outcome;
        }
        if result.error.is_some() {
            core.log().warn(format!(
                "automation: the scan stopped early, saving the {} pages that arrived",
                result.pages.len()
            ));
        }
        if gone {
            core.log()
                .warn("automation: the scan's profile is gone, saving with the active one");
        }
        // blank back sides stay out and the stack is split as the profile says, as in the windows
        let order = order.unwrap_or_else(|| save_order(&result.pages, profile.drop_blank));
        // the pages of documents that are nowhere yet, but kept to be sent again
        let mut waiting: Vec<u64> = Vec::new();
        let (done, save_error): (Vec<u64>, Option<String>) =
            match core.save_parts_as(&order, name, &profile).await {
                Ok(saved) => {
                    let mut error = None;
                    let mut at = 0;
                    for part in &saved.parts {
                        // `done` has the pages document by document
                        let pages = saved.done.get(at..at + part.pages).unwrap_or_default();
                        at += part.pages;
                        if part.nowhere {
                            waiting.extend(pages);
                            error = error.or_else(|| part.note());
                        } else {
                            outcome.documents.push(SavedDoc::from(part));
                        }
                    }
                    (saved.done, saved.error.or(error))
                }
                Err(e) => (Vec::new(), Some(e)),
            };
        // in the order and with the turns they were to be saved with
        let some = |ids: &[u64]| ScanResult {
            pages: order
                .iter()
                .filter(|(id, _)| ids.contains(id))
                .filter_map(|(id, turn)| {
                    let p = result.pages.iter().find(|p| p.id == *id)?;
                    Some(PageInfo {
                        rotate: *turn,
                        ..p.clone()
                    })
                })
                .collect(),
            error: save_error.clone(),
            profile: result.profile.clone(),
            cancelled: result.cancelled,
        };
        if !waiting.is_empty() && self.keep.also_waiting() {
            // what this does not take either is not lost
            let kept = self.keep.keep(core, some(&waiting), name, &profile).await;
            outcome
                .documents
                .extend(kept.saved.iter().map(SavedDoc::from));
        }
        let unsaved: Vec<u64> = order
            .iter()
            .map(|(id, _)| *id)
            .filter(|id| !done.contains(id))
            .collect();
        // the saved pages and the blank ones left out are no longer needed
        let forget: Vec<u64> = result
            .pages
            .iter()
            .map(|p| p.id)
            .filter(|id| !unsaved.contains(id))
            .collect();
        core.discard(&forget);
        if !unsaved.is_empty() {
            let rest = some(&unsaved);
            let mut again = rest.clone();
            let kept = self.keep.keep(core, rest, name, &profile).await;
            outcome
                .documents
                .extend(kept.saved.iter().map(SavedDoc::from));
            if !kept.left.is_empty() {
                match left {
                    Some(left) => {
                        again.pages.retain(|p| kept.left.contains(&p.id));
                        again.error = None;
                        left(again);
                    }
                    None => {
                        let held = core.leave_for_rescue(&kept.left);
                        if !held.is_empty() {
                            core.log().error(format!(
                                "automation: {} pages are saved nowhere and not on the disk, \
                                 trying again until there is room",
                                held.len()
                            ));
                            again.pages.retain(|p| held.contains(&p.id));
                            again.error = None;
                            lock(&self.held).push((again, source));
                        }
                    }
                }
            }
        }
        if let Some(e) = save_error {
            outcome.error = Some(match outcome.error.take() {
                Some(scan) => format!("{scan} {e}"),
                None => e,
            });
        }
        if let Some(message) = outcome.error.clone() {
            self.emit(Event::ScanFailed {
                profile: profile.name.clone(),
                source,
                message,
            });
        }
        self.finished(&outcome, source);
        outcome
    }

    fn finished(&self, o: &Outcome, source: Source) {
        self.emit(Event::ScanFinished {
            profile: o.profile.clone(),
            source,
            pages: o.pages,
            documents: o.documents.len(),
        });
    }
}
