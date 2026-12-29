//! eSCL scan jobs: one at a time, scanned with the app's core and handed out page by page (JPEG)
//! or as one PDF. Nothing is written to disk; the pages are forgotten once delivered, cancelled
//! or left unfetched for [`IDLE`].

use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use hyper::body::Bytes;
use lectoscan_app::core::{Connection, Core, ScanValues, save_order};
use lectoscan_app::diag::Log;
use lectoscan_app::i18n::t;
use lectoscan_app::profiles::Format;
use tokio::sync::watch;

use crate::xml::{Adf, DocFormat, JobInfo, JobState, Request, State, Status};

/// A finished scan whose pages nobody fetches is dropped after this long.
pub const IDLE: Duration = Duration::from_secs(5 * 60);
/// Finished jobs stay in the status this long (clients read how their job ended)...
const KEEP: Duration = Duration::from_secs(10 * 60);
/// ...and at most this many.
const KEEP_JOBS: usize = 10;
/// How long a feeder problem of the last job is reported (afterwards the status poll's view).
const ADF_PROBLEM: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// The scanner feeds, or the PDF is being built.
    Scanning,
    /// Pages ready to fetch.
    Ready,
    Completed,
    Canceled,
    Aborted,
}

#[derive(Debug)]
struct Job {
    id: String,
    made: Instant,
    /// Last fetched or made: for dropping jobs nobody fetches.
    touched: Instant,
    ended: Option<Instant>,
    req: Request,
    phase: Phase,
    /// The pages to hand out (id, clockwise turn), in order.
    order: Vec<(u64, u16)>,
    /// JPEG: the next page of `order`; PDF: 1 once fetched. Moves on when a document was sent
    /// whole (see [`Sent`]).
    next: usize,
    /// The PDF until it is fetched.
    pdf: Option<Bytes>,
    /// Every page the core holds for this job.
    held: Vec<u64>,
    /// What the feeder said when the scan brought nothing.
    adf: Option<Adf>,
}

impl Job {
    fn documents(&self) -> usize {
        match self.req.format {
            DocFormat::Jpeg => self.order.len(),
            DocFormat::Pdf => usize::from(!self.order.is_empty()),
        }
    }

    fn info(&self, now: Instant) -> JobInfo {
        let (state, reason) = match self.phase {
            Phase::Scanning => (JobState::Processing, "JobScanning"),
            Phase::Ready => (JobState::Processing, "JobTransferring"),
            Phase::Completed => (JobState::Completed, "JobCompletedSuccessfully"),
            Phase::Canceled => (JobState::Canceled, "JobCanceledByUser"),
            Phase::Aborted => (JobState::Aborted, "AbortedBySystem"),
        };
        let done = self.next.min(self.documents());
        JobInfo {
            uuid: self.id.clone(),
            age: now.saturating_duration_since(self.made).as_secs(),
            images_completed: done,
            images_to_transfer: if self.phase == Phase::Ready {
                self.documents() - done
            } else {
                0
            },
            state,
            reason,
        }
    }
}

/// Why a job is not taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Busy {
    /// A scan runs already (an eSCL job's, the button's or the app's).
    Scanning,
    /// The scanner is not reachable for Lectoscan: asleep, off, or held by another program.
    Unavailable,
}

/// What fetching the next document gave.
#[derive(Debug)]
pub enum Next {
    /// The next page's JPEG, or the PDF; [`Sent::whole`] once the client has it.
    Document(Bytes, DocFormat, Sent),
    /// Nothing more: every document was fetched, or the job ended without any (HTTP 404).
    End,
    /// No such job (HTTP 404).
    Unknown,
    /// Still scanning: ask again (HTTP 503).
    NotYet,
    /// Building the page failed (HTTP 500).
    Failed(String),
}

/// A document on its way to the client. Only when it was sent whole it counts as fetched: after a
/// connection that broke the client asks again and gets the same one.
#[derive(Debug)]
pub struct Sent {
    jobs: Weak<Jobs>,
    id: String,
    index: usize,
}

impl Sent {
    pub fn whole(self) {
        if let Some(jobs) = self.jobs.upgrade() {
            jobs.fetched(&self.id, self.index);
        }
    }
}

/// The feeder problem an error message of the core names.
fn adf_problem(error: &str) -> Option<Adf> {
    if error.contains(&t("net.paper_jam")) {
        Some(Adf::Jam)
    } else if error.contains(&t("net.feeder_empty")) {
        Some(Adf::Empty)
    } else {
        None
    }
}

/// Whether a connection state lets Lectoscan scan.
fn usable(c: &Connection) -> bool {
    matches!(c, Connection::Connected | Connection::ProfileMissing)
}

/// The jobs of one eSCL server.
pub struct Jobs {
    core: Arc<Core>,
    list: Mutex<Vec<Job>>,
    changed: watch::Sender<u64>,
    /// Whether the scanner feeds for a job right now.
    scans: watch::Sender<bool>,
}

impl Jobs {
    pub fn new(core: Arc<Core>) -> Arc<Jobs> {
        Arc::new(Jobs {
            core,
            list: Mutex::new(Vec::new()),
            changed: watch::Sender::new(0),
            scans: watch::Sender::new(false),
        })
    }

    /// The core's log.
    pub fn log(&self) -> &Arc<Log> {
        self.core.log()
    }

    /// A client opened the scanner, starts a scan or fetches pages: paper put in is for it.
    pub fn client_used(&self) {
        self.core.network_client_used();
    }

    /// A client asked for the status.
    pub fn client_asked(&self) {
        self.core.network_client_asked();
    }

    /// Turns true when a job's scan starts and false once the scanner is done with it (building
    /// a PDF comes after that), for a window that shows it.
    pub fn scans(&self) -> watch::Receiver<bool> {
        self.scans.subscribe()
    }

    /// Whether the scanner reads both sides (also said before the model is known).
    pub fn duplex(&self) -> bool {
        self.core.model().is_none_or(|m| m.duplex)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<Job>> {
        self.list.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn notify(&self) {
        self.changed.send_modify(|n| *n = n.wrapping_add(1));
    }

    fn scanning(list: &[Job]) -> bool {
        list.iter().any(|j| j.phase == Phase::Scanning)
    }

    /// Ends `job` as `phase` and forgets its pages.
    fn end(&self, job: &mut Job, phase: Phase) {
        job.phase = phase;
        job.ended = Some(Instant::now());
        job.pdf = None;
        self.core.discard(&job.held);
    }

    /// Starts a scan job with `req`: the scanner feeds everything in it. Refused while another
    /// scan runs or the scanner is not reachable; a finished job nobody fetched gives way.
    pub async fn create(self: &Arc<Self>, req: Request) -> Result<String, Busy> {
        if self.core.is_scanning() || Self::scanning(&self.lock()) {
            return Err(Busy::Scanning);
        }
        if !usable(&self.core.connect().await) {
            return Err(Busy::Unavailable);
        }
        let id = uuid::Uuid::new_v4().to_string();
        {
            let mut list = self.lock();
            if self.core.is_scanning() || Self::scanning(&list) {
                return Err(Busy::Scanning);
            }
            for job in list.iter_mut().filter(|j| j.phase == Phase::Ready) {
                self.core
                    .log()
                    .info("eSCL: an unfetched job gives way to a new one");
                self.end(job, Phase::Canceled);
            }
            let now = Instant::now();
            list.insert(
                0,
                Job {
                    id: id.clone(),
                    made: now,
                    touched: now,
                    ended: None,
                    req,
                    phase: Phase::Scanning,
                    order: Vec::new(),
                    next: 0,
                    pdf: None,
                    held: Vec::new(),
                    adf: None,
                },
            );
        }
        self.scans.send_replace(true);
        self.notify();
        self.core.log().info(format!(
            "eSCL: scan job started: {} dpi, {}, {}, {}{}",
            req.dpi,
            req.mode.log_name(),
            if req.duplex {
                "both sides"
            } else {
                "front only"
            },
            match req.format {
                DocFormat::Jpeg => "JPEG",
                DocFormat::Pdf => "PDF",
            },
            if req.photo { ", photo" } else { "" }
        ));
        let jobs = self.clone();
        let job = id.clone();
        tokio::spawn(async move { jobs.run(&job, req).await });
        Ok(id)
    }

    /// Scans for the job `id` and makes its documents ready.
    async fn run(&self, id: &str, req: Request) {
        let result = self
            .core
            .scan_values(ScanValues {
                dpi: req.dpi,
                mode: req.mode,
                duplex: req.duplex,
                photo: req.photo,
            })
            .await;
        self.scans.send_replace(false);
        let held: Vec<u64> = result.pages.iter().map(|p| p.id).collect();
        // empty back sides stay out of a double-sided scan, as in the app
        let order = save_order(&result.pages, req.duplex);
        let left_out: Vec<u64> = held
            .iter()
            .copied()
            .filter(|id| !order.iter().any(|(o, _)| o == id))
            .collect();
        self.core.discard(&left_out);
        let pdf = if req.format == DocFormat::Pdf && !order.is_empty() {
            Some(self.core.render(&order, Format::Pdf, true).await)
        } else {
            None
        };
        let mut list = self.lock();
        let Some(job) = list.iter_mut().find(|j| j.id == id) else {
            self.core.discard(&held);
            return;
        };
        job.held = held;
        job.order = order;
        job.touched = Instant::now();
        if job.phase == Phase::Canceled {
            self.core.discard(&job.held);
        } else if job.order.is_empty() {
            job.adf = result.error.as_deref().and_then(adf_problem);
            self.core.log().info(format!(
                "eSCL: scan job ended without pages{}",
                match job.adf {
                    Some(Adf::Empty) => ": no paper in the feeder",
                    Some(Adf::Jam) => ": paper jam",
                    _ => "",
                }
            ));
            self.end(job, Phase::Aborted);
        } else {
            match pdf {
                Some(Err(e)) => {
                    self.core
                        .log()
                        .error(format!("eSCL: building the PDF failed: {e}"));
                    self.end(job, Phase::Aborted);
                }
                Some(Ok(mut docs)) => {
                    job.pdf = docs.pop().map(Bytes::from);
                    // the PDF holds them now
                    self.core.discard(&job.held);
                    job.phase = Phase::Ready;
                }
                None => job.phase = Phase::Ready,
            }
            if job.phase == Phase::Ready {
                self.core
                    .log()
                    .info(format!("eSCL: {} pages ready to fetch", job.order.len()));
            }
        }
        drop(list);
        self.notify();
    }

    /// The job's next document, waiting up to `wait` while it is still being scanned.
    pub async fn next_document(self: &Arc<Self>, id: &str, wait: Duration) -> Next {
        let sent = |index| Sent {
            jobs: Arc::downgrade(self),
            id: id.to_owned(),
            index,
        };
        let until = tokio::time::Instant::now() + wait;
        let mut rx = self.changed.subscribe();
        loop {
            rx.borrow_and_update();
            let page = {
                let mut list = self.lock();
                let Some(job) = list.iter_mut().find(|j| j.id == id) else {
                    return Next::Unknown;
                };
                job.touched = Instant::now();
                match (job.phase, job.req.format) {
                    (Phase::Scanning, _) => None,
                    (Phase::Ready, DocFormat::Pdf) => {
                        return match job.pdf.clone() {
                            Some(pdf) => Next::Document(pdf, DocFormat::Pdf, sent(0)),
                            None => Next::End,
                        };
                    }
                    (Phase::Ready, DocFormat::Jpeg) => match job.order.get(job.next).copied() {
                        Some(p) => Some((p, job.next)),
                        None => {
                            self.end(job, Phase::Completed);
                            return Next::End;
                        }
                    },
                    _ => return Next::End,
                }
            };
            if let Some((p, index)) = page {
                let r = self.core.render(&[p], Format::Jpeg, false).await;
                return match r {
                    Ok(mut docs) if !docs.is_empty() => {
                        let jpeg = docs.swap_remove(0).into();
                        Next::Document(jpeg, DocFormat::Jpeg, sent(index))
                    }
                    // it will not get better: the client goes on with the next page
                    Ok(_) => {
                        self.fetched(id, index);
                        Next::Failed(t("error.page_gone"))
                    }
                    Err(e) => {
                        self.fetched(id, index);
                        self.core
                            .log()
                            .error(format!("eSCL: building a page failed: {e}"));
                        Next::Failed(e)
                    }
                };
            }
            if tokio::time::timeout_at(until, rx.changed()).await.is_err() {
                return Next::NotYet;
            }
        }
    }

    /// Document `index` of the job `id` reached its client: the next one is its turn.
    fn fetched(&self, id: &str, index: usize) {
        let mut list = self.lock();
        let Some(job) = list
            .iter_mut()
            .find(|j| j.id == id && j.phase == Phase::Ready && j.next == index)
        else {
            return;
        };
        job.touched = Instant::now();
        job.next += 1;
        if job.next < job.documents() {
            self.core.discard(&[job.order[index].0]);
        } else {
            self.core.log().info(match job.req.format {
                DocFormat::Pdf => "eSCL: PDF fetched".to_owned(),
                DocFormat::Jpeg => format!("eSCL: all {} pages fetched", job.order.len()),
            });
            self.end(job, Phase::Completed);
        }
        drop(list);
        self.notify();
    }

    /// Cancels the job `id`: a running scan still finishes (the scanner cannot be stopped
    /// mid-stack), its pages are then forgotten. `false` if there is no such job.
    pub fn cancel(&self, id: &str) -> bool {
        let mut list = self.lock();
        let Some(job) = list.iter_mut().find(|j| j.id == id) else {
            return false;
        };
        // clients also delete a job they fetched completely: nothing to cancel then
        let open = matches!(job.phase, Phase::Scanning | Phase::Ready);
        match job.phase {
            // `run` forgets the pages when the scan is over
            Phase::Scanning => {
                job.phase = Phase::Canceled;
                job.ended = Some(Instant::now());
            }
            Phase::Ready => self.end(job, Phase::Canceled),
            _ => {}
        }
        drop(list);
        if open {
            self.core.log().info("eSCL: scan job cancelled");
            self.notify();
        }
        true
    }

    /// Whether an eSCL job scans right now.
    pub fn busy(&self) -> bool {
        Self::scanning(&self.lock())
    }

    /// Whether a job scans, or waits for its client to fetch it.
    pub fn open(&self) -> bool {
        self.lock()
            .iter()
            .any(|j| matches!(j.phase, Phase::Scanning | Phase::Ready))
    }

    /// The server stopped: ends every job and forgets its pages. A running scan still finishes,
    /// `run` then forgets its pages.
    pub fn close(&self) {
        let mut list = self.lock();
        for job in list.iter_mut() {
            match job.phase {
                Phase::Scanning => {
                    job.phase = Phase::Canceled;
                    job.ended = Some(Instant::now());
                }
                Phase::Ready => self.end(job, Phase::Canceled),
                // a page whose client went away while it was built
                _ => self.core.discard(&job.held),
            }
        }
        drop(list);
        self.notify();
    }

    /// The status: processing while any scan runs, stopped while the scanner is not reachable
    /// for Lectoscan (asleep, or held by another program or computer), else idle; the feeder as
    /// the last job or status poll saw it; the jobs, newest first.
    pub fn status(&self) -> Status {
        let now = Instant::now();
        let loaded = self.core.paper_loaded();
        // a device that asks is about to scan: look for paper again
        self.core.wake();
        let list = self.lock();
        let state = if self.core.is_scanning() || Self::scanning(&list) {
            State::Processing
        } else if self.core.last_connection().is_some_and(|c| !usable(&c)) {
            State::Stopped
        } else {
            State::Idle
        };
        let recent_problem = list
            .iter()
            .find(|j| j.ended.is_some() || j.phase == Phase::Scanning)
            .filter(|j| {
                j.ended
                    .is_some_and(|e| now.saturating_duration_since(e) < ADF_PROBLEM)
            })
            .and_then(|j| j.adf);
        let adf = recent_problem
            .or_else(|| loaded.map(|loaded| if loaded { Adf::Loaded } else { Adf::Empty }));
        Status {
            state,
            adf,
            jobs: list.iter().map(|j| j.info(now)).collect(),
        }
    }

    /// Drops jobs nobody fetched for [`IDLE`] and old finished ones.
    pub fn expire(&self) {
        let now = Instant::now();
        let mut list = self.lock();
        for job in list.iter_mut() {
            if job.phase == Phase::Ready && now.saturating_duration_since(job.touched) >= IDLE {
                self.core
                    .log()
                    .warn("eSCL: a scan job was not fetched, its pages are dropped");
                self.end(job, Phase::Aborted);
            }
        }
        let mut kept = 0;
        list.retain(|j| {
            let old = j
                .ended
                .is_some_and(|e| now.saturating_duration_since(e) >= KEEP);
            kept += 1;
            let keep =
                !old && (kept <= KEEP_JOBS || matches!(j.phase, Phase::Scanning | Phase::Ready));
            if !keep {
                // a page whose client went away while it was built
                self.core.discard(&j.held);
            }
            keep
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn feeder_problems_from_the_messages() {
        let empty = lectoscan_app::messages::net_error(&lectoscan_net::Error::FeederEmpty);
        assert_eq!(adf_problem(&empty), Some(Adf::Empty));
        assert_eq!(adf_problem(&t("net.paper_jam")), Some(Adf::Jam));
        assert_eq!(adf_problem("connection lost"), None);
    }
}
