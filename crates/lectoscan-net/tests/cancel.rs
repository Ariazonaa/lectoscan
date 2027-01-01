//! A scan the person stops, in every dialect: the sheet being read is finished, no other one is
//! fed, the scanner's job is closed, and the next scan brings the sheets that are left.

use std::time::Duration;

use lectoscan_net::fake::{FakeApproval, FakeHandle, FakeModel, FakeScanner};
use lectoscan_net::ix500::Access;
use lectoscan_net::{Error, Identity, ScanSettings, Session, Stop, Trigger, Trust, ix2500};

const MODELS: [FakeModel; 6] = [
    FakeModel::Ix1600,
    FakeModel::Ix1500,
    FakeModel::Ix500,
    FakeModel::Ix100,
    FakeModel::Ix1300,
    FakeModel::Ix2500,
];

const SETTINGS: ScanSettings = ScanSettings {
    color: true,
    dpi: 300,
    duplex: false,
    double_feed: true,
};

fn identity() -> Identity {
    Identity {
        host_id: 0x1122334455667788u64.to_be_bytes(),
        host_mac: [2, 0, 0, 0, 0, 1],
        host_port: 0,
        user_id: "aaaabbbbccccddddeeeeffff00001111".into(),
        prof_id: "99998888777766665555444433332222".into(),
    }
}

async fn open(model: FakeModel, test: &str) -> (FakeHandle, Session) {
    let (ep, h) = FakeScanner::start_as(model).await;
    let access = Access::none().with_sheet_wait(Duration::from_millis(200));
    let mut trust = Trust::none();
    if model == FakeModel::Ix2500 {
        h.ix2500_approval(FakeApproval::After(1));
        let dir =
            std::env::temp_dir().join(format!("lectoscan-cancel-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        trust = Trust::file(dir.join("ix2500.json"));
        ix2500::pair(ep, &identity(), &trust).await.unwrap();
        // read by the session when it opens, not needed after
        let s = Session::open_full(ep, identity(), None, &trust, &access)
            .await
            .unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        return (h, s);
    }
    let s = Session::open_full(ep, identity(), None, &trust, &access)
        .await
        .unwrap();
    (h, s)
}

/// Scans what is left; the sheet numbers.
async fn rest(s: &mut Session) -> Vec<u32> {
    let pages = s.scan(SETTINGS, Trigger::Pc).await.unwrap();
    pages.iter().map(|p| p.sheet).collect()
}

#[tokio::test]
async fn between_two_sheets_no_other_sheet_is_fed() {
    for model in MODELS {
        let (h, mut s) = open(model, "between").await;
        h.pages(5);
        let stop = Stop::default();
        let mut sheets = Vec::new();
        let r = s
            .scan_until(SETTINGS, Trigger::Pc, &stop, |p| {
                sheets.push(p.sheet);
                if p.sheet == 2 {
                    stop.ask();
                }
            })
            .await;
        assert!(matches!(r, Err(Error::Cancelled)), "{model:?}: {r:?}");
        assert_eq!((sheets, h.pages_left()), (vec![1, 2], 3), "{model:?}");
        assert_eq!(rest(&mut s).await, [1, 2, 3], "{model:?}: the next scan");
    }
}

#[tokio::test]
async fn the_sheet_being_read_is_finished() {
    for model in MODELS {
        let (h, mut s) = open(model, "sheet").await;
        h.pages(4);
        h.feed_delay(Duration::from_millis(400));
        let stop = Stop::default();
        let mut sheets = Vec::new();
        let (r, ()) = tokio::join!(
            s.scan_until(SETTINGS, Trigger::Pc, &stop, |p| sheets.push(p.sheet)),
            async {
                while h.sheets_fed() == 0 {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
                stop.ask();
            }
        );
        assert!(matches!(r, Err(Error::Cancelled)), "{model:?}: {r:?}");
        // the fake iX2500 counts a sheet when it can be fetched: the next one may be asked for
        let done = sheets.len();
        let most = if model == FakeModel::Ix2500 { 2 } else { 1 };
        assert!((1..=most).contains(&done), "{model:?}: {sheets:?}");
        let all: Vec<u32> = (1..=4).collect();
        assert_eq!(sheets, all[..done], "{model:?}");
        assert_eq!(h.pages_left() as usize, 4 - done, "{model:?}");
        h.feed_delay(Duration::ZERO);
        assert_eq!(rest(&mut s).await, all[..4 - done], "{model:?}");
    }
}

#[tokio::test]
async fn stopped_before_the_first_sheet_nothing_is_fed() {
    for model in MODELS {
        let (h, mut s) = open(model, "before").await;
        h.pages(2);
        let stop = Stop::default();
        stop.ask();
        let r = s
            .scan_until(SETTINGS, Trigger::Button, &stop, |_| panic!("a page"))
            .await;
        assert!(matches!(r, Err(Error::Cancelled)), "{model:?}: {r:?}");
        assert_eq!((h.sheets_fed(), h.pages_left()), (0, 2), "{model:?}");
        assert_eq!(rest(&mut s).await, [1, 2], "{model:?}: the next scan");
    }
}

/// The iX1600 shows the press of its button until a job ran: without one the cancelled scan
/// would start again by itself.
#[tokio::test]
async fn a_cancelled_button_scan_answers_the_press() {
    let (h, mut s) = open(FakeModel::Ix1600, "button").await;
    h.pages(2);
    h.button_after(Duration::ZERO);
    assert!(s.status().await.unwrap().button_requested());
    let stop = Stop::default();
    stop.ask();
    let r = s.scan_until(SETTINGS, Trigger::Button, &stop, |_| {}).await;
    assert!(matches!(r, Err(Error::Cancelled)), "{r:?}");
    assert!(!s.status().await.unwrap().button_requested());
}

/// A scanner that goes silent in the middle of a sheet: who waits gives up, and the job is closed
/// as soon as the scanner answers again.
#[tokio::test]
async fn after_a_dropped_scan_the_job_is_closed() {
    for model in MODELS {
        let (h, mut s) = open(model, "silent").await;
        h.pages(4);
        let mut sheets = Vec::new();
        let stop = Stop::default();
        let dropped = tokio::time::timeout(
            Duration::from_secs(1),
            s.scan_until(SETTINGS, Trigger::Pc, &stop, |p| {
                sheets.push(p.sheet);
                h.stall_on(0x28);
            }),
        )
        .await;
        assert!(dropped.is_err(), "{model:?}: {dropped:?}");
        assert_eq!(sheets, [1], "{model:?}");
        h.clear_stall();
        s.release().await.unwrap();
        if model == FakeModel::Ix2500 {
            assert_eq!(h.ix2500_lock(), None, "the scan lock is free");
            assert!(h.ix2500_task().is_none(), "the job ended");
        } else {
            let last = h.cdbs().last().unwrap()[0];
            assert_eq!(last, 0xD6, "{model:?}");
        }
        let left = h.pages_left();
        assert!(left >= 2, "{model:?}: {left}");
        let n = rest(&mut s).await.len();
        assert_eq!(n as u32, left, "{model:?}: the next scan");
        // nothing is open any more: releasing again tells the scanner nothing
        let before = (h.cdbs().len(), h.ix2500_calls().len());
        s.release().await.unwrap();
        assert_eq!(
            (h.cdbs().len(), h.ix2500_calls().len()),
            before,
            "{model:?}"
        );
    }
}

/// The iX2500 is only told what is known of it, and no error.
#[tokio::test]
async fn a_cancelled_ix2500_job_ends_like_any_other() {
    let (h, mut s) = open(FakeModel::Ix2500, "end").await;
    h.pages(4);
    let stop = Stop::default();
    let r = s
        .scan_until(SETTINGS, Trigger::Pc, &stop, |_| {
            stop.ask();
        })
        .await;
    assert!(matches!(r, Err(Error::Cancelled)), "{r:?}");
    assert!(h.ix2500_notified().is_empty());
    assert!(h.ix2500_calls().iter().all(|c| !c.contains("cancel")));
    assert_eq!(h.ix2500_lock(), None);
    assert_eq!(rest(&mut s).await, [1, 2, 3]);
}

/// The scanner forgot the session while it was silent.
#[tokio::test]
async fn a_dropped_ix2500_job_ends_in_a_new_session() {
    let (h, mut s) = open(FakeModel::Ix2500, "forgot").await;
    h.pages(3);
    let stop = Stop::default();
    let dropped = tokio::time::timeout(
        Duration::from_secs(1),
        s.scan_until(SETTINGS, Trigger::Pc, &stop, |_| h.stall_on(0x28)),
    )
    .await;
    assert!(dropped.is_err());
    h.clear_stall();
    h.ix2500_drop_sessions();
    s.release().await.unwrap();
    assert_eq!(h.ix2500_lock(), None);
    assert!(!rest(&mut s).await.is_empty());
}

/// A second press of the button during a scan that was cancelled and dropped starts no scan.
#[tokio::test]
async fn presses_during_a_dropped_scan_are_forgotten() {
    for model in [FakeModel::Ix1500, FakeModel::Ix500, FakeModel::Ix1300] {
        let (h, mut s) = open(model, "press").await;
        h.pages(3);
        let stop = Stop::default();
        let dropped = tokio::time::timeout(
            Duration::from_millis(1500),
            s.scan_until(SETTINGS, Trigger::Pc, &stop, |_| {
                h.stall_on(0x28);
                h.button_after(Duration::ZERO);
            }),
        )
        .await;
        assert!(dropped.is_err(), "{model:?}");
        h.clear_stall();
        s.release().await.unwrap();
        assert!(!s.take_button_press(), "{model:?}");
    }
}

/// Waits until the scan only waits for another sheet.
async fn until_between(stop: &Stop) {
    let mut b = stop.between();
    let waits = b.wait_for(|b| *b);
    tokio::time::timeout(Duration::from_secs(10), waits)
        .await
        .expect("never between two sheets")
        .unwrap();
}

async fn open_ix100() -> (FakeHandle, Session) {
    let (ep, h) = FakeScanner::start_as(FakeModel::Ix100).await;
    // long enough that only what the test does ends the wait
    let access = Access::none().with_sheet_wait(Duration::from_secs(60));
    let s = Session::open_full(ep, identity(), None, &Trust::none(), &access)
        .await
        .unwrap();
    (h, s)
}

/// The iX100 cannot tell that the stack is over: pressing its button again does, by the notice it
/// sends or, where that does not arrive, by its status.
#[tokio::test]
async fn a_second_press_finishes_the_ix100s_scan() {
    for by_status in [false, true] {
        let (h, mut s) = open_ix100().await;
        h.pages(2);
        let stop = Stop::default();
        let mut sheets = Vec::new();
        let (r, ()) = tokio::join!(
            s.scan_until(SETTINGS, Trigger::Button, &stop, |p| sheets.push(p.sheet)),
            async {
                until_between(&stop).await;
                if by_status {
                    h.ix500_switch(true);
                } else {
                    h.button_after(Duration::ZERO);
                }
            }
        );
        r.unwrap();
        assert_eq!(sheets, [1, 2]);
        // the press ended this scan, it starts no other one
        assert!(!s.status().await.unwrap().button_requested());
        assert!(!s.take_button_press());
        h.ix500_switch(false);
        assert!(!s.status().await.unwrap().button_requested());
        h.ix500_switch(true);
        assert!(s.status().await.unwrap().button_requested(), "a new press");
    }
}

/// A status that still shows the press the scan began with ends nothing.
#[tokio::test]
async fn the_press_that_started_the_ix100_does_not_finish_it() {
    let (h, mut s) = open_ix100().await;
    h.pages(1);
    h.ix500_switch(true);
    let stop = Stop::default();
    let mut sheets = Vec::new();
    let (r, ()) = tokio::join!(
        s.scan_until(SETTINGS, Trigger::Button, &stop, |p| sheets.push(p.sheet)),
        async {
            until_between(&stop).await;
            tokio::time::sleep(Duration::from_millis(700)).await;
            assert!(*stop.between().borrow());
            h.pages(1);
            let mut b = stop.between();
            b.wait_for(|b| !*b).await.unwrap();
            until_between(&stop).await;
            stop.ask();
        }
    );
    // asked while only the wait was left: the scan is complete, not cancelled
    r.unwrap();
    assert_eq!(sheets, [1, 2]);
}

/// A phone that scans over the network does not wait as long as a person at the scanner.
#[tokio::test]
async fn a_scan_for_somebody_impatient_waits_shorter() {
    let (h, mut s) = open_ix100().await;
    h.pages(1);
    let stop = Stop::with_sheet_wait(Duration::from_millis(300));
    let t = std::time::Instant::now();
    s.scan_until(SETTINGS, Trigger::Pc, &stop, |_| {})
        .await
        .unwrap();
    assert!(t.elapsed() < Duration::from_secs(20), "{:?}", t.elapsed());
}
