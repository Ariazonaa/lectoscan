//! Stopping a scan that runs.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::sync::watch;

/// How long a scanner may deliver nothing once the person wants the scan stopped. A sheet on its
/// way sends data several times a second; the pause between two parts is longest while the sheet
/// is pulled in at 600 dpi, some seconds.
pub const SILENT: Duration = Duration::from_secs(6);
/// A sheet is waited for no longer than this, however busily the scanner delivers it.
pub const LONGEST: Duration = Duration::from_secs(60);

/// The person's wish to stop one scan: whoever starts a scan makes one, hands a clone to the scan
/// and keeps the other. It belongs to that scan only, so asking late stops nothing else.
///
/// The scan looks at it before each sheet and then ends with [`Error::Cancelled`](crate::Error::Cancelled);
/// the sheet being read is finished. Who waits for the scan gives up when [`overdue`](Self::overdue)
/// says that the scanner delivers no more.
#[derive(Debug, Clone)]
pub struct Stop(Arc<Inner>);

#[derive(Debug)]
struct Inner {
    /// When it was asked first.
    asked: watch::Sender<Option<Instant>>,
    /// When the scanner last delivered something.
    heard: Mutex<Option<Instant>>,
    /// See [`Stop::between`].
    between: watch::Sender<bool>,
    /// See [`Stop::runs_out`].
    runs_out: watch::Sender<bool>,
    /// See [`Stop::with_sheet_wait`].
    sheet_wait: Option<Duration>,
}

impl Default for Stop {
    fn default() -> Self {
        Self::new(None)
    }
}

impl Stop {
    fn new(sheet_wait: Option<Duration>) -> Self {
        Stop(Arc::new(Inner {
            asked: watch::Sender::new(None),
            heard: Mutex::new(None),
            between: watch::Sender::new(false),
            runs_out: watch::Sender::new(false),
            sheet_wait,
        }))
    }

    /// For a scan that waits at most `wait` for another sheet (see [`between`](Self::between)),
    /// however long the scanner's own wait is: whoever asked for it has no patience.
    pub fn with_sheet_wait(wait: Duration) -> Self {
        Self::new(Some(wait))
    }

    /// See [`with_sheet_wait`](Self::with_sheet_wait).
    pub(crate) fn sheet_wait(&self) -> Option<Duration> {
        self.0.sheet_wait
    }

    /// Asks the scan to stop; `false` when that was asked before.
    pub fn ask(&self) -> bool {
        self.0.asked.send_if_modified(|a| {
            let first = a.is_none();
            a.get_or_insert_with(Instant::now);
            first
        })
    }

    /// Whether the scan is to stop.
    pub fn asked(&self) -> bool {
        self.0.asked.borrow().is_some()
    }

    /// Waits until the scan is to stop.
    pub async fn wait(&self) {
        // the sender lives as long as `self`
        let _ = self.0.asked.subscribe().wait_for(Option::is_some).await;
    }

    /// Whether the scan only waits for somebody to put in another sheet (the iX100 cannot tell
    /// that a stack is over). Asked to stop then, it ends as complete, not as cancelled.
    pub fn between(&self) -> watch::Receiver<bool> {
        self.0.between.subscribe()
    }

    /// See [`between`](Self::between).
    pub(crate) fn set_between(&self, waits: bool) {
        self.0
            .between
            .send_if_modified(|b| std::mem::replace(b, waits) != waits);
    }

    /// Whether the scanner feeds by itself by now and nothing known stops it: an iX1600 told to end
    /// its job after two sheets of five pulled the other three through all the same, and their
    /// pages were lost (2027-01-01). So every sheet is read to the end of the stack, also when the
    /// scan is to stop, and it ends as complete.
    pub fn runs_out(&self) -> bool {
        *self.0.runs_out.borrow()
    }

    /// See [`runs_out`](Self::runs_out): the first sheet was fed.
    pub(crate) fn set_runs_out(&self) {
        self.0.runs_out.send_replace(true);
    }

    /// The scanner delivered a part of a page.
    pub fn heard(&self) {
        *self.0.heard.lock().unwrap_or_else(|p| p.into_inner()) = Some(Instant::now());
    }

    /// Waits until the scan is to stop and the scanner then delivers nothing for [`SILENT`], or
    /// is not done after [`LONGEST`] (a stack that [runs out](Self::runs_out) may take longer).
    pub async fn overdue(&self) {
        self.overdue_after(SILENT, LONGEST).await;
    }

    async fn overdue_after(&self, silent: Duration, longest: Duration) {
        self.wait().await;
        loop {
            let asked = self.0.asked.borrow().unwrap_or_else(Instant::now);
            let heard = *self.0.heard.lock().unwrap_or_else(|p| p.into_inner());
            let quiet = heard.map_or(asked, |h| h.max(asked)) + silent;
            let until = if self.runs_out() {
                quiet
            } else {
                quiet.min(asked + longest)
            };
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return;
            }
            tokio::time::sleep(left).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn only_the_first_wish_counts_and_every_clone_sees_it() {
        let a = Stop::default();
        let b = a.clone();
        assert!(!b.asked());
        let waits = tokio::spawn({
            let b = b.clone();
            async move { b.wait().await }
        });
        tokio::task::yield_now().await;
        assert!(a.ask());
        assert!(!b.ask(), "a second click changes nothing");
        assert!(b.asked());
        waits.await.unwrap();
        b.wait().await;
        assert!(!Stop::default().asked(), "the next scan has its own");
    }

    #[tokio::test]
    async fn a_scanner_that_delivers_gets_more_time_but_not_for_ever() {
        let ms = Duration::from_millis;
        let s = Stop::default();
        assert!(
            tokio::time::timeout(ms(100), s.overdue_after(ms(10), ms(20)))
                .await
                .is_err(),
            "nobody asked"
        );
        s.ask();
        let t = Instant::now();
        s.overdue_after(ms(150), ms(5000)).await;
        assert!(t.elapsed() < ms(1000), "{:?}", t.elapsed());

        let s = Stop::default();
        s.ask();
        let busy = tokio::spawn({
            let s = s.clone();
            async move {
                loop {
                    s.heard();
                    tokio::time::sleep(ms(20)).await;
                }
            }
        });
        let t = Instant::now();
        s.overdue_after(ms(300), ms(1000)).await;
        assert!(t.elapsed() >= ms(950), "{:?}", t.elapsed());
        busy.abort();
    }
}
