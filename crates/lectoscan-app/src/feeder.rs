//! Continuous scanning, as ScanSnap Home offers it: "Continue scanning" collects the pages of
//! several scans into one document until "Finish" (or a timeout), and "Scan as soon as paper is
//! in the feeder" starts a scan without the Scan button. Together they scan sheet by sheet.
//!
//! The hosts (the desktop app and the service) hold the collected pages; this module has the
//! rules they share. The core feeds [`PaperWatch`] with every status poll (see
//! [`Core::poll`](crate::core::Core::poll)).

use std::time::{Duration, Instant};

use crate::core::ScanResult;
use crate::settings::Settings;

/// Seconds without a new scan after which a collected document is finished by itself.
pub const DEFAULT_CONTINUE_SECS: u32 = 300;
/// Seconds paper must rest in the feeder before a scan starts on its own.
pub const DEFAULT_SETTLE_SECS: u32 = 2;
/// The longest wait before a scan starts on its own, whatever the settings file says.
const MAX_SETTLE_SECS: u32 = 30;

/// How long a collected document waits for more paper; `None`: until "Finish".
pub fn continue_timeout(s: &Settings) -> Option<Duration> {
    (s.continue_timeout_secs > 0).then(|| Duration::from_secs(u64::from(s.continue_timeout_secs)))
}

/// How long paper rests in the feeder before a scan starts on its own.
pub fn paper_settle(s: &Settings) -> Duration {
    Duration::from_secs(u64::from(s.paper_settle_secs.min(MAX_SETTLE_SECS)))
}

/// Watches the feeder's paper sensor, poll by poll, and says when a scan is to start on its
/// own: once per insertion, after the paper rested for the settle time. Paper that is already
/// there at the first look, or that stays after a scan that did not empty the feeder (a jam, a
/// lost connection), must leave the feeder before it counts again.
#[derive(Debug, Default)]
pub struct PaperWatch {
    state: Paper,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Paper {
    /// Not looked yet.
    #[default]
    Unknown,
    /// The feeder is empty.
    Empty,
    /// Paper was put in at this time; no scan yet.
    Settling(Instant),
    /// This paper was used (a scan started, was refused, or it was there at the first look).
    Used,
}

impl PaperWatch {
    pub fn new() -> PaperWatch {
        PaperWatch::default()
    }

    /// One poll's answer (`paper`: paper in the feeder) at `now`: `true` once the paper put in
    /// has rested for `settle`. The insertion counts as used from then on.
    pub fn seen(&mut self, paper: bool, now: Instant, settle: Duration) -> bool {
        let (state, start) = match (self.state, paper) {
            (_, false) => (Paper::Empty, false),
            (Paper::Unknown | Paper::Used, true) => (Paper::Used, false),
            (Paper::Empty, true) if settle.is_zero() => (Paper::Used, true),
            (Paper::Empty, true) => (Paper::Settling(now), false),
            (Paper::Settling(since), true) if now.duration_since(since) >= settle => {
                (Paper::Used, true)
            }
            (settling @ Paper::Settling(_), true) => (settling, false),
        };
        self.state = state;
        start
    }

    /// A scan ended. `emptied`: it fed until the feeder was empty, so paper seen from now on
    /// was put in afresh (sheet by sheet: the next sheet may go in while the pages are still
    /// prepared). Otherwise (a jam, an error) the paper left in must leave first.
    pub fn scan_ended(&mut self, emptied: bool) {
        self.state = if emptied { Paper::Empty } else { Paper::Used };
    }

    /// Paper is in the feeder and a scan will start once it rested (for the log and tests).
    pub fn settling(&self) -> bool {
        matches!(self.state, Paper::Settling(_))
    }
}

/// How long an AirScan device counts as using the scanner after it opened it or scanned. Some
/// phone apps ask once when the scanner is chosen and then stay silent until the scan starts, so
/// this has to cover fetching the paper.
const CLIENT_ACTIVE: Duration = Duration::from_secs(5 * 60);
/// Other clients ask for the status again and again while their window is open: this long after
/// the last time they still count...
const CLIENT_ASKED: Duration = Duration::from_secs(60);
/// ...but not longer than this after they opened the scanner: some programs ask all day.
const CLIENT_WATCHES: Duration = Duration::from_secs(30 * 60);

/// Whether a phone or another computer is about to scan over the network (AirScan). Paper put
/// in then is meant for it, so no scan starts on its own.
#[derive(Debug, Default)]
pub struct NetworkClient {
    /// It opened the scanner, scanned or fetched pages.
    used: Option<Instant>,
    /// It asked for the status.
    asked: Option<Instant>,
}

impl NetworkClient {
    /// It opened the scanner (its capabilities), started a scan or fetched pages.
    pub fn used(&mut self, now: Instant) {
        self.used = Some(now);
    }

    /// It asked for the status, which clients do again and again while their window is open.
    pub fn asked(&mut self, now: Instant) {
        self.asked = Some(now);
    }

    /// Whether it counts as using the scanner at `now`.
    pub fn active(&self, now: Instant) -> bool {
        let within = |t: Option<Instant>, d: Duration| {
            t.is_some_and(|t| now.saturating_duration_since(t) < d)
        };
        within(self.used, CLIENT_ACTIVE)
            || (within(self.asked, CLIENT_ASKED) && within(self.used, CLIENT_WATCHES))
    }
}

/// A document being collected with "Continue scanning": the profile it is scanned with and when
/// its last scan ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Collecting {
    /// The profile's id (the scans' [`ScanResult::profile`]).
    pub profile: String,
    last: Instant,
}

impl Collecting {
    /// A document of `profile` whose first scan ended at `now`.
    pub fn new(profile: &str, now: Instant) -> Collecting {
        Collecting {
            profile: profile.to_owned(),
            last: now,
        }
    }

    /// Another scan ended at `now`: the wait for more paper starts again.
    pub fn more(&mut self, now: Instant) {
        self.last = now;
    }

    /// Whether the wait for more paper is over at `now` (never without a `timeout`).
    pub fn due(&self, now: Instant, timeout: Option<Duration>) -> bool {
        timeout.is_some_and(|t| now.duration_since(self.last) >= t)
    }
}

/// Adds the pages of `more` after those of `into`, their sheets counted on from its last one;
/// the error is the newest scan's.
pub fn append(into: &mut ScanResult, more: ScanResult) {
    let sheets = into.pages.iter().map(|p| p.sheet).max().unwrap_or(0);
    into.pages.extend(more.pages.into_iter().map(|mut p| {
        p.sheet += sheets;
        p
    }));
    into.error = more.error;
    into.cancelled = more.cancelled;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::PageInfo;

    const SETTLE: Duration = Duration::from_secs(2);

    fn ms(start: Instant, n: u64) -> Instant {
        start + Duration::from_millis(n)
    }

    #[test]
    fn paper_put_in_starts_once_after_resting() {
        let t = Instant::now();
        let mut w = PaperWatch::new();
        assert!(!w.seen(false, t, SETTLE));
        assert!(!w.seen(true, ms(t, 250), SETTLE));
        assert!(w.settling());
        assert!(!w.seen(true, ms(t, 2000), SETTLE), "not rested long enough");
        assert!(w.seen(true, ms(t, 2250), SETTLE));
        // the same paper never starts again
        assert!(!w.seen(true, ms(t, 2500), SETTLE));
        assert!(!w.seen(true, ms(t, 60_000), SETTLE));
        // taken out and put in again: a new insertion
        assert!(!w.seen(false, ms(t, 61_000), SETTLE));
        assert!(!w.seen(true, ms(t, 61_250), SETTLE));
        assert!(w.seen(true, ms(t, 63_250), SETTLE));
    }

    #[test]
    fn paper_taken_out_while_resting_starts_over() {
        let t = Instant::now();
        let mut w = PaperWatch::new();
        w.seen(false, t, SETTLE);
        w.seen(true, ms(t, 250), SETTLE);
        w.seen(false, ms(t, 1500), SETTLE);
        assert!(!w.seen(true, ms(t, 1750), SETTLE));
        assert!(
            !w.seen(true, ms(t, 2500), SETTLE),
            "the wait counts from the new insertion"
        );
        assert!(w.seen(true, ms(t, 3750), SETTLE));
    }

    #[test]
    fn paper_there_at_the_first_look_does_not_start() {
        let t = Instant::now();
        let mut w = PaperWatch::new();
        assert!(!w.seen(true, t, SETTLE));
        assert!(!w.seen(true, ms(t, 10_000), SETTLE));
        assert!(!w.settling());
        w.seen(false, ms(t, 10_250), SETTLE);
        w.seen(true, ms(t, 10_500), SETTLE);
        assert!(w.seen(true, ms(t, 12_500), SETTLE));
    }

    #[test]
    fn without_a_wait_the_first_look_at_new_paper_starts() {
        let t = Instant::now();
        let mut w = PaperWatch::new();
        w.seen(false, t, Duration::ZERO);
        assert!(w.seen(true, ms(t, 250), Duration::ZERO));
        assert!(!w.seen(true, ms(t, 500), Duration::ZERO));
    }

    #[test]
    fn after_a_scan_that_emptied_the_feeder_new_paper_counts_at_once() {
        let t = Instant::now();
        let mut w = PaperWatch::new();
        w.seen(false, t, SETTLE);
        w.seen(true, ms(t, 250), SETTLE);
        assert!(w.seen(true, ms(t, 2250), SETTLE));
        // the scan ran; the next sheet went in while its pages were prepared
        w.scan_ended(true);
        assert!(!w.seen(true, ms(t, 9000), SETTLE));
        assert!(w.seen(true, ms(t, 11_000), SETTLE));
    }

    #[test]
    fn after_a_jam_the_paper_must_leave_first() {
        let t = Instant::now();
        let mut w = PaperWatch::new();
        w.seen(false, t, SETTLE);
        w.seen(true, ms(t, 250), SETTLE);
        w.seen(true, ms(t, 2250), SETTLE);
        w.scan_ended(false);
        assert!(!w.seen(true, ms(t, 5000), SETTLE));
        assert!(!w.seen(true, ms(t, 50_000), SETTLE));
        w.seen(false, ms(t, 51_000), SETTLE);
        w.seen(true, ms(t, 52_000), SETTLE);
        assert!(w.seen(true, ms(t, 54_000), SETTLE));
    }

    #[test]
    fn a_button_scan_while_paper_rests_uses_it() {
        let t = Instant::now();
        let mut w = PaperWatch::new();
        w.seen(false, t, SETTLE);
        w.seen(true, ms(t, 250), SETTLE);
        // the Scan button was pressed meanwhile and the scan stopped early
        w.scan_ended(false);
        assert!(!w.seen(true, ms(t, 5000), SETTLE));
    }

    fn secs(start: Instant, n: u64) -> Instant {
        start + Duration::from_secs(n)
    }

    #[test]
    fn a_network_client_holds_paper_back_for_five_minutes() {
        let t = Instant::now();
        let mut c = NetworkClient::default();
        assert!(!c.active(t), "nobody asked yet");
        c.used(t);
        assert!(c.active(secs(t, 299)), "silent since it opened the scanner");
        assert!(!c.active(secs(t, 300)));
        c.used(secs(t, 400));
        assert!(c.active(secs(t, 699)));
    }

    #[test]
    fn asking_for_the_status_keeps_a_client_active_but_not_forever() {
        let t = Instant::now();
        let mut c = NetworkClient::default();
        c.asked(t);
        assert!(!c.active(t), "a status alone is no client about to scan");
        c.used(t);
        for n in (0..1800).step_by(30) {
            c.asked(secs(t, n));
            assert!(c.active(secs(t, n + 1)), "after {n} s");
        }
        // a program that watches the status all day must not switch scanning on paper off
        c.asked(secs(t, 1830));
        assert!(!c.active(secs(t, 1831)));
        c.used(secs(t, 1900));
        assert!(c.active(secs(t, 1901)));
    }

    #[test]
    fn the_settings_give_the_waits() {
        let mut s = Settings::default();
        assert_eq!(continue_timeout(&s), Some(Duration::from_secs(300)));
        assert_eq!(paper_settle(&s), Duration::from_secs(2));
        s.continue_timeout_secs = 0;
        assert_eq!(continue_timeout(&s), None, "never");
        s.paper_settle_secs = 3600;
        assert_eq!(paper_settle(&s), Duration::from_secs(30));
    }

    #[test]
    fn a_collected_document_waits_for_more_until_its_timeout() {
        let t = Instant::now();
        let mut c = Collecting::new("p1", t);
        let five = Some(Duration::from_secs(300));
        assert!(!c.due(ms(t, 299_000), five));
        assert!(c.due(ms(t, 300_000), five));
        c.more(ms(t, 200_000));
        assert!(!c.due(ms(t, 300_000), five), "a new scan restarts the wait");
        assert!(c.due(ms(t, 500_000), five));
        assert!(!c.due(ms(t, 100_000_000), None), "never by itself");
    }

    fn page(id: u64, sheet: u32, side: &'static str) -> PageInfo {
        PageInfo {
            keep: None,
            id,
            sheet,
            side,
            width: 10,
            height: 10,
            rotate: 0,
            blank: false,
        }
    }

    #[test]
    fn appended_pages_follow_with_their_sheets_counted_on() {
        let mut doc = ScanResult {
            pages: vec![page(1, 1, "front"), page(2, 1, "back")],
            error: None,
            profile: "p1".into(),
            cancelled: false,
        };
        let more = ScanResult {
            pages: vec![page(5, 1, "front"), page(6, 2, "front")],
            error: Some("jam".into()),
            profile: "p1".into(),
            cancelled: false,
        };
        append(&mut doc, more);
        let got: Vec<(u64, u32)> = doc.pages.iter().map(|p| (p.id, p.sheet)).collect();
        assert_eq!(got, vec![(1, 1), (2, 1), (5, 2), (6, 3)]);
        assert_eq!(doc.error.as_deref(), Some("jam"));
        // a scan that brought nothing changes only the message
        append(
            &mut doc,
            ScanResult {
                pages: Vec::new(),
                error: None,
                profile: "p1".into(),
                cancelled: false,
            },
        );
        assert_eq!(doc.pages.len(), 4);
        assert_eq!(doc.error, None);
    }
}
