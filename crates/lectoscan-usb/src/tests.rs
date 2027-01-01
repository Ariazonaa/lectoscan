//! The scan against the simulated scanner.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use lectoscan_net::{Error, Page, ScanSettings, Stop};
use lectoscan_proto::classic::{ColorOrder, usb_model};
use lectoscan_proto::scsi::Side;

use crate::fake::{Fake, Sense, Sheet, State};
use crate::link::{Port, UsbLink};
use crate::{End, UsbScanner};

const JAM: Sense = (3, 0x80, 0x01);
const DOUBLE: Sense = (3, 0x80, 0x07);
const NOT_YET: Sense = (3, 0x80, 0x13);
const NOT_READY: Sense = (3, 0x80, 0x31);
const INVALID: Sense = (5, 0x26, 0x00);
const ATTENTION: Sense = (6, 0x00, 0x00);

const SETTINGS: ScanSettings = ScanSettings {
    color: true,
    dpi: 150,
    duplex: true,
    double_feed: true,
};

fn open(state: State) -> (Fake, UsbScanner<Fake>) {
    open_as(state, 0x1632)
}

fn open_as(state: State, product: u16) -> (Fake, UsbScanner<Fake>) {
    let fake = Fake::new(state);
    let model = usb_model(0x04c5, product).unwrap();
    let mut scanner = UsbScanner::with_pipe(fake.clone(), model).unwrap();
    scanner.hurry();
    fake.state().log.clear();
    (fake, scanner)
}

fn with(sheets: &[Sheet]) -> State {
    State {
        sheets: sheets.iter().copied().collect(),
        ..State::default()
    }
}

fn scan(s: &mut UsbScanner<Fake>, settings: ScanSettings) -> (Vec<Page>, Result<End, Error>) {
    let mut pages = Vec::new();
    let end = s.scan_each(settings, &AtomicBool::new(false), |p| pages.push(p));
    (pages, end)
}

fn pixel(p: &Page, x: u32, y: u32) -> [u8; 3] {
    let i = image::load_from_memory(&p.jpeg).unwrap().to_rgb8();
    assert_eq!((i.width(), i.height()), (p.width, p.height));
    i.get_pixel(x, y).0
}

fn near(a: [u8; 3], b: [u8; 3]) -> bool {
    a.iter().zip(b).all(|(&a, b)| a.abs_diff(b) < 12)
}

#[test]
fn reads_every_sheet_with_both_sides_and_the_right_colours() {
    // the first sheet needs several reads, front and back of different length
    let (_, mut s) = open(with(&[(1700, 1690), (40, 40)]));
    assert_eq!(s.device().product, "ScanSnap iX1600");
    let (pages, end) = scan(&mut s, SETTINGS);
    assert_eq!(end.unwrap(), End::FeederEmpty);
    let got: Vec<_> = pages.iter().map(|p| (p.sheet, p.side, p.height)).collect();
    assert_eq!(
        got,
        [
            (1, Side::Front, 1700),
            (1, Side::Back, 1690),
            (2, Side::Front, 40),
            (2, Side::Back, 40)
        ]
    );
    assert!(near(pixel(&pages[0], 5, 5), [0xdf, 0x1f, 0x1f]));
    assert!(near(pixel(&pages[0], 5, 1698), [0, 0, 0]), "last lines");
    assert!(near(pixel(&pages[1], 5, 1685), [0x1f, 0x1f, 0xdf]));
    assert!(s.warnings().is_empty());
}

#[test]
fn filled_up_reads_do_not_become_image() {
    let mut state = with(&[(700, 300)]);
    state.fills = true;
    let (_, mut s) = open(state);
    let (pages, end) = scan(&mut s, SETTINGS);
    end.unwrap();
    assert_eq!((pages[0].height, pages[1].height), (700, 300));
}

/// An S1500 on Windows 10 (issue #13): "250381 bytes instead of 250368".
#[test]
fn a_status_in_the_same_read_as_the_image_is_no_error() {
    let mut glued = 0;
    for dpi in [150, 200, 300, 600] {
        // the last read of a side ends anywhere, also with a full packet
        for lines in [512, 700, 1024] {
            let settings = ScanSettings { dpi, ..SETTINGS };
            let state = || State {
                driver: true,
                ..with(&[(lines, lines), (lines, 40)])
            };
            let (fake, mut s) = open(state());
            let (pages, end) = scan(&mut s, settings);
            assert_eq!(end.unwrap(), End::FeederEmpty, "{dpi} dpi, {lines} lines");
            glued += fake.state().glued;
            // the same image as without the driver
            let (_, mut plain) = open(State {
                driver: false,
                ..state()
            });
            let (want, _) = scan(&mut plain, settings);
            assert_eq!(pages.len(), 4);
            for (a, b) in pages.iter().zip(&want) {
                assert_eq!((a.width, a.height), (b.width, b.height));
                assert!(
                    a.jpeg == b.jpeg,
                    "{dpi} dpi, {lines} lines, sheet {}",
                    a.sheet
                );
            }
        }
    }
    assert!(glued > 0, "it never happened here");
}

#[test]
fn a_refusal_without_a_data_part_is_understood() {
    for op in [0x12, 0xc2] {
        let (_, mut s) = open(State {
            bare_refusals: true,
            faults: vec![(op, if op == 0x12 { 9 } else { 0 }, ATTENTION)],
            ..with(&[(40, 40)])
        });
        assert!(s.hardware_status().is_ok(), "{op:02x}");
        assert_eq!(scan(&mut s, SETTINGS).0.len(), 2);
    }
}

#[test]
fn a_scan_that_broke_off_lets_go_of_the_sheet() {
    // an answer nobody can make sense of in the middle of the image
    let (fake, mut s) = open(with(&[(1700, 1690)]));
    fake.state().garbles = Some(0x28);
    let (pages, end) = scan(&mut s, SETTINGS);
    assert!(matches!(end, Err(Error::Protocol(_))), "{end:?}");
    assert!(pages.is_empty());
    let log = fake.state().log.clone();
    let stopped = log.iter().rposition(|&op| op == 0xf1);
    assert!(
        stopped > log.iter().rposition(|&op| op == 0x28),
        "told to stop"
    );
    // and it can go on
    fake.state().sheets.push_back((40, 40));
    assert_eq!(scan(&mut s, SETTINGS).0.len(), 2);
}

#[test]
fn a_side_that_ends_first_does_not_cut_the_other() {
    for sheet in [(10, 1500), (1500, 10), (900, 1500)] {
        let mut state = with(&[sheet]);
        state.ends_early = true;
        let (_, mut s) = open(state);
        let (pages, end) = scan(&mut s, SETTINGS);
        end.unwrap();
        let got = (pages[0].height as usize, pages[1].height as usize);
        assert_eq!(got, sheet);
    }
}

#[test]
fn a_sheet_as_long_as_the_window_ends_without_a_remark() {
    let (_, mut s) = open(with(&[(2228, 2228)]));
    let (pages, end) = scan(&mut s, SETTINGS);
    end.unwrap();
    assert_eq!((pages[0].height, pages[1].height), (2228, 2228));
}

#[test]
fn simplex_asks_for_the_front_only() {
    let (fake, mut s) = open(with(&[(30, 30)]));
    let settings = ScanSettings {
        duplex: false,
        ..SETTINGS
    };
    let (pages, end) = scan(&mut s, settings);
    end.unwrap();
    assert_eq!(pages.len(), 1);
    assert_eq!(fake.state().windows.len(), 72);
}

#[test]
fn the_order_of_the_commands() {
    let (fake, mut s) = open(with(&[(10, 10)]));
    scan(&mut s, SETTINGS).1.unwrap();
    assert_eq!(
        fake.state().log,
        [
            0xc2, 0x15, 0x15, 0x15, 0x15, 0x15, 0x24, 0x2a, 0xf1, // panel, settings, lamp
            0x31, 0x00, 0x1b, 0x80, 0x80, 0xf1, 0x28, 0xf1, 0x28, // the sheet
            0x31, // none left
            0xf1, 0x31, 0x15, // the job is over, the panel is free again
        ]
    );
}

#[test]
fn the_ix500_gets_its_extra_settings() {
    let (fake, mut s) = open_as(with(&[(10, 10)]), 0x132b);
    scan(&mut s, SETTINGS).1.unwrap();
    let log = fake.state().log.clone();
    assert_eq!(log[1], 0x1d);
    assert_eq!(log.iter().filter(|&&c| c == 0x2a).count(), 2);
    assert!(
        !log.contains(&0x00),
        "must not be asked whether it is ready"
    );
}

#[test]
fn an_empty_feeder_starts_nothing() {
    let (fake, mut s) = open(with(&[]));
    let (pages, end) = scan(&mut s, SETTINGS);
    assert!(matches!(end, Err(Error::FeederEmpty)) && pages.is_empty());
    assert_eq!(fake.state().log, [0xc2, 0x31, 0x15]);
}

#[test]
fn a_jam_keeps_the_sheets_before_it_and_stops_the_scan() {
    for op in [0x31, 0x28] {
        let mut state = with(&[(10, 10), (10, 10)]);
        // the second feed, or the first image read of the second sheet (four reads before it)
        state.faults = vec![(op, if op == 0x31 { 1 } else { 6 }, JAM)];
        let (fake, mut s) = open(state);
        let (pages, end) = scan(&mut s, SETTINGS);
        assert!(matches!(end, Err(Error::Scanner(s)) if s.is_paper_jam()));
        assert_eq!(pages.len(), 2, "{op:02x}");
        assert!(fake.state().log.ends_with(&[0xf1, 0x31, 0x15]));
        // and the next scan works
        fake.state().sheets = [(10, 10)].into();
        assert_eq!(scan(&mut s, SETTINGS).0.len(), 2);
    }
}

#[test]
fn wifi_left_on_is_said_in_words() {
    let mut state = with(&[(10, 10)]);
    state.faults = vec![(0x31, 0, (3, 0x80, 0x33))];
    let (_, mut s) = open(state);
    let (pages, end) = scan(&mut s, SETTINGS);
    assert!(pages.is_empty());
    assert!(end.unwrap_err().to_string().contains("Wi-Fi"));
}

#[test]
fn a_double_feed_is_an_error_and_its_sheet_is_not_handed_on() {
    let mut state = with(&[(10, 10)]);
    state.faults = vec![(0x28, 3, DOUBLE)];
    let (fake, mut s) = open(state);
    let (pages, end) = scan(&mut s, SETTINGS);
    assert!(matches!(end, Err(Error::Scanner(s)) if s.is_double_feed()));
    assert!(pages.is_empty());
    assert_eq!(fake.state().double_feed, Some(0x90));
}

#[test]
fn no_scan_without_the_double_feed_detection_asked_for() {
    let refused = || {
        let mut state = with(&[(10, 10)]);
        state.faults = vec![(0x15, 4, INVALID)]; // the MODE SELECT for it
        open(state).1
    };
    let (pages, end) = scan(&mut refused(), SETTINGS);
    assert!(matches!(end, Err(Error::Scanner(_))) && pages.is_empty());
    // not asked for: a warning
    let mut s = refused();
    let settings = ScanSettings {
        double_feed: false,
        ..SETTINGS
    };
    scan(&mut s, settings).1.unwrap();
    assert_eq!(s.warnings().len(), 1);
}

#[test]
fn waits_for_an_image_that_is_not_there_yet() {
    let mut state = with(&[(10, 10)]);
    state.faults = vec![(0x28, 2, NOT_YET), (0x28, 0, NOT_YET), (0xf1, 1, NOT_YET)];
    let (_, mut s) = open(state);
    let (pages, end) = scan(&mut s, SETTINGS);
    end.unwrap();
    assert_eq!(pages.len(), 2);
}

#[test]
fn a_change_reported_first_is_no_error() {
    let mut state = with(&[(10, 10)]);
    state.faults = vec![(0xc2, 0, ATTENTION), (0x31, 0, ATTENTION)];
    let (_, mut s) = open(state);
    let (pages, end) = scan(&mut s, SETTINGS);
    end.unwrap();
    assert_eq!(pages.len(), 2);
}

#[test]
fn lost_image_data_is_an_error_and_never_a_shorter_page() {
    let mut state = with(&[(10, 10)]);
    state.loses = 90;
    let (_, mut s) = open(state);
    let (pages, end) = scan(&mut s, SETTINGS);
    assert!(matches!(end, Err(Error::Protocol(_))) && pages.is_empty());
}

#[test]
fn after_a_timeout_nothing_more_is_sent() {
    let mut state = with(&[(10, 10)]);
    state.silent = Some(0x31);
    let (fake, mut s) = open(state);
    let (_, end) = scan(&mut s, SETTINGS);
    assert!(matches!(end, Err(Error::Timeout(_))));
    let sent = fake.state().log.len();
    assert!(scan(&mut s, SETTINGS).1.is_err());
    assert_eq!(fake.state().log.len(), sent);
}

#[test]
fn stopping_keeps_the_sheets_that_are_done() {
    let (fake, mut s) = open(with(&[(10, 10), (10, 10), (10, 10)]));
    let stop = AtomicBool::new(false);
    let mut pages = 0;
    let end = s.scan_each(SETTINGS, &stop, |_| {
        pages += 1;
        stop.store(true, Ordering::SeqCst);
    });
    assert_eq!((end.unwrap(), pages), (End::Cancelled, 2));
    assert!(fake.state().log.ends_with(&[0xf1, 0x31, 0x15]));
}

#[test]
fn the_person_stops_in_the_middle_of_a_sheet_and_it_is_finished() {
    let stop = Stop::default();
    let mut state = with(&[(10, 10), (10, 10), (10, 10)]);
    state.stops = Some((1, stop.clone()));
    let (fake, mut s) = open(state);
    let mut pages = 0;
    let never = AtomicBool::new(false);
    let end = s.scan_until(SETTINGS, &stop, &never, |_| pages += 1);
    assert_eq!((end.unwrap(), pages), (End::Cancelled, 2));
    assert!(stop.asked());
    assert_eq!(fake.state().sheets.len(), 2, "no other sheet is fed");
    assert!(fake.state().log.ends_with(&[0xf1, 0x31, 0x15]));
    let (pages, end) = scan(&mut s, SETTINGS);
    assert_eq!((pages.len(), end.unwrap()), (4, End::FeederEmpty));
}

/// Who waits for a scan that delivers nothing gives up: the scanner lets go of the sheet and is
/// there for the next scan.
#[tokio::test(flavor = "multi_thread")]
async fn a_scan_nobody_waits_for_gives_the_scanner_back() {
    struct Plug(Fake);
    impl Port for Plug {
        fn present(&self) -> bool {
            true
        }
        fn open(&self) -> Option<Result<UsbScanner, Error>> {
            Some(self.0.connect())
        }
    }
    let mut state = with(&[(10, 10), (10, 10), (10, 10)]);
    state.user_id = "0123456789abcdef0123456789abcdef".into();
    state.stuck = true;
    let fake = Fake::new(state);
    let opened = UsbLink::open(Arc::new(Plug(fake.clone())), None).await;
    let (mut link, _) = opened.unwrap().unwrap();
    let stop = Stop::default();
    let half = Duration::from_millis(500);
    let scan = link.scan_until(SETTINGS, &stop, |_| panic!("a page"));
    assert!(tokio::time::timeout(half, scan).await.is_err());
    link.release().await.unwrap();
    assert!(fake.state().log.ends_with(&[0xf1, 0x31, 0x15]));
    fake.state().stuck = false;
    let mut pages = 0;
    link.scan_each(SETTINGS, |_| pages += 1).await.unwrap();
    assert_eq!(pages, 4, "the two sheets left");
}

#[test]
fn a_resolution_the_scanner_does_not_have() {
    let (fake, mut s) = open(with(&[(10, 10)]));
    let settings = ScanSettings {
        dpi: 1200,
        ..SETTINGS
    };
    assert!(matches!(scan(&mut s, settings).1, Err(Error::Rejected(_))));
    assert!(fake.state().log.is_empty());
}

#[test]
fn the_udev_rule_names_every_model() {
    let rules = include_str!("../../../packaging/linux/70-lectoscan-usb.rules");
    for m in lectoscan_proto::classic::USB_MODELS {
        for (vendor, product) in m.ids {
            let line = rules
                .lines()
                .find(|l| l.contains(&format!("\"{vendor:04x}\"")))
                .unwrap();
            assert!(line.contains(&format!("{product:04x}")), "{}", m.name);
        }
    }
}

#[test]
fn the_long_status_has_the_button_and_the_wifi() {
    let (fake, mut s) = open(with(&[(10, 10)]));
    assert!(!s.wifi_on().unwrap());
    fake.state().button = true;
    fake.state().wifi = 0xd0;
    let st = s.hardware_status().unwrap();
    assert!(st.button_requested() && st.paper_loaded());
    assert!(s.wifi_on().unwrap());
}

#[test]
fn a_scanner_that_only_knows_the_short_status() {
    let mut state = with(&[(10, 10)]);
    state.faults = vec![(0xc2, 0, (5, 0x24, 0x00))];
    state.button = true;
    let (fake, mut s) = open(state);
    let st = s.hardware_status().unwrap();
    assert!(st.button_requested() && st.paper_loaded());
    let before = fake.state().log.len();
    s.hardware_status().unwrap();
    assert_eq!(fake.state().log.len(), before + 1, "it is not asked again");
}

#[test]
fn signs_in_so_that_the_panel_unlocks_its_button() {
    let mut state = with(&[(10, 10)]);
    state.user_id = "0123456789abcdef0123456789abcdef".into();
    state.chosen = "profile-2".into();
    let (fake, mut s) = open(state);
    assert!(s.sign_in().unwrap());
    let id = fake.state().user_id.clone();
    assert_eq!(fake.state().signed_in, Some(id));
    assert_eq!(fake.state().panel_mode, Some(6));
    let chosen = s.selected_profile().unwrap().unwrap();
    assert_eq!(chosen.prof_id, "profile-2");
    // a scan leaves the panel free, one without paper too
    scan(&mut s, SETTINGS).1.unwrap();
    assert!(fake.state().counts_from_zero);
    assert_eq!(fake.state().panel_mode, Some(5));
    s.sign_in().unwrap();
    assert!(scan(&mut s, SETTINGS).1.is_err());
    assert_eq!(fake.state().panel_mode, Some(5));
}

#[test]
fn waits_for_a_scanner_that_just_woke_up() {
    // an iX1600 that was opened a moment ago refuses the first feeds; no paper moved then
    let mut state = with(&[(10, 10), (10, 10)]);
    state.user_id = "0123456789abcdef0123456789abcdef".into();
    // three feeds in a row
    state.faults = vec![(0x31, 0, NOT_READY); 3];
    let (fake, mut s) = open(state);
    let (pages, end) = scan(&mut s, SETTINGS);
    end.unwrap();
    assert_eq!(pages.len(), 4);
    assert!(fake.state().signed_in.is_some(), "it signs in again");
    assert!(
        s.warnings()[0].contains("asked 3 times"),
        "{:?}",
        s.warnings()
    );

    // not for ever, and not after a sheet: that one would be missing
    let (_, mut s) = open(State {
        faults: vec![(0x31, 0, NOT_READY); 1000],
        ..with(&[(10, 10)])
    });
    let e = scan(&mut s, SETTINGS).1.unwrap_err();
    assert!(matches!(e, Error::Scanner(s) if s.is_not_ready()), "{e}");
    let (_, mut s) = open(State {
        faults: vec![(0x31, 1, NOT_READY)],
        ..with(&[(10, 10), (10, 10)])
    });
    let (pages, end) = scan(&mut s, SETTINGS);
    assert_eq!(pages.len(), 2);
    assert!(end.is_err());
}

#[test]
fn a_scanner_without_profiles_or_panel_still_scans() {
    let (fake, mut s) = open(with(&[(10, 10)]));
    assert!(s.sign_in().is_err());
    assert_eq!(scan(&mut s, SETTINGS).0.len(), 2);
    assert_eq!(fake.state().signed_in, None);

    let (fake, mut s) = open_as(with(&[(10, 10)]), 0x132b);
    fake.state().log.clear();
    assert!(!s.sign_in().unwrap());
    assert_eq!(s.selected_profile().unwrap(), None);
    assert!(fake.state().log.is_empty(), "an iX500 is not asked");
}

#[test]
fn drops_what_a_program_before_left_unread() {
    let mut status = vec![0u8; 13];
    status[0] = 0x53;
    let mut state = with(&[(10, 10)]);
    state.unread = [vec![7; 48], status].into();
    let (_, mut s) = open(state);
    assert_eq!(s.device().product, "ScanSnap iX1600");
    assert_eq!(scan(&mut s, SETTINGS).0.len(), 2);
}

#[test]
fn colours_in_every_order_a_scanner_may_want() {
    for order in ColorOrder::ALL {
        let mut state = with(&[(40, 40), (40, 40)]);
        state.order = Some(order);
        let (_, mut s) = open_as(state, 0x11a2);
        let (pages, end) = scan(&mut s, SETTINGS);
        assert_eq!(end.unwrap(), End::FeederEmpty);
        assert_eq!(pages.len(), 4);
        assert!(
            near(pixel(&pages[0], 5, 5), [0xdf, 0x1f, 0x1f]),
            "{order:?}"
        );
        assert!(
            near(pixel(&pages[3], 5, 5), [0x1f, 0x1f, 0xdf]),
            "{order:?}"
        );
        assert_eq!(s.warnings().is_empty(), order == ColorOrder::Rgb);
    }
    // refused for another reason: that is said
    let mut state = with(&[(10, 10)]);
    state.faults = vec![(0x24, 0, INVALID); 3];
    let (_, mut s) = open_as(state, 0x11a2);
    let e = scan(&mut s, SETTINGS).1.unwrap_err();
    assert!(matches!(e, Error::Scanner(s) if s.key == 5), "{e}");
}

#[test]
fn an_s1500_is_asked_for_the_short_status_and_tells_of_its_button_twice() {
    let (fake, mut s) = open_as(with(&[(10, 10)]), 0x11a2);
    let st = s.hardware_status().unwrap();
    assert!(!st.button_requested() && st.paper_loaded());
    assert_eq!(fake.state().log, [0xc2], "asked once");
    assert!(!s.wifi_on().unwrap());
    fake.state().held = true;
    assert!(s.hardware_status().unwrap().button_requested());
    fake.state().held = false;
    fake.state().button = true;
    assert!(s.hardware_status().unwrap().button_requested());

    // on an iX1600 that bit is a long press
    let (fake, mut s) = open(with(&[(10, 10)]));
    fake.state().held = true;
    assert!(!s.hardware_status().unwrap().button_requested());
}

#[test]
fn an_s500_has_nothing_to_notice_double_feeds_with() {
    for (product, asked) in [(0x11a2, Some(0x90)), (0x10fe, None), (0x116f, None)] {
        let (fake, mut s) = open_as(with(&[(10, 10)]), product);
        assert_eq!(scan(&mut s, SETTINGS).0.len(), 2);
        assert_eq!(fake.state().double_feed, asked, "{product:04x}");
    }
}

/// It says so with an error code instead of the busy status: asked again, nothing is lost.
#[test]
fn a_scanner_that_is_busy_for_a_moment_is_waited_for() {
    for busy in [(2, 0, 0), (3, 0x80, 0x32), NOT_YET] {
        // paper, window, lamp, scan, feed, image
        for op in [0xc2, 0x24, 0xf1, 0x1b, 0x31, 0x28] {
            let (_, mut s) = open(State {
                faults: vec![(op, 0, busy), (op, 0, busy)],
                ..with(&[(40, 40), (50, 30)])
            });
            let (pages, end) = scan(&mut s, SETTINGS);
            assert_eq!(end.unwrap(), End::FeederEmpty, "{op:02x} {busy:?}");
            let heights: Vec<u32> = pages.iter().map(|p| p.height).collect();
            assert_eq!(heights, [40, 40, 50, 30], "{op:02x} {busy:?}");
        }
    }
}

/// Someone waits for these: a scanner that says nothing must not hold up the app for minutes.
#[test]
fn connecting_and_looking_at_the_status_wait_only_briefly() {
    let (fake, mut s) = open(with(&[(10, 10)]));
    s.hardware_status().unwrap();
    s.paper_loaded().unwrap();
    assert!(fake.state().longest <= std::time::Duration::from_secs(10));
    // a sheet takes its time
    assert_eq!(scan(&mut s, SETTINGS).0.len(), 2);
    assert_eq!(fake.state().longest, std::time::Duration::from_secs(30));
}

#[test]
fn too_little_paper_is_an_empty_feeder() {
    let (_, mut s) = open(State {
        faults: vec![(0x31, 1, (3, 0x80, 0x30))],
        ..with(&[(40, 40), (40, 40)])
    });
    let (pages, end) = scan(&mut s, SETTINGS);
    assert_eq!((pages.len(), end.unwrap()), (2, End::FeederEmpty));
}

/// Windows' scanner driver hands on two answers in one read now and then: nothing of the above may
/// depend on which driver the scanner has.
#[test]
fn all_of_it_again_behind_windows_scanner_driver() {
    crate::fake::BEHIND_DRIVER.set(true);
    for again in [
        reads_every_sheet_with_both_sides_and_the_right_colours,
        filled_up_reads_do_not_become_image,
        a_refusal_without_a_data_part_is_understood,
        a_scan_that_broke_off_lets_go_of_the_sheet,
        a_side_that_ends_first_does_not_cut_the_other,
        a_sheet_as_long_as_the_window_ends_without_a_remark,
        simplex_asks_for_the_front_only,
        the_order_of_the_commands,
        the_ix500_gets_its_extra_settings,
        an_empty_feeder_starts_nothing,
        a_jam_keeps_the_sheets_before_it_and_stops_the_scan,
        wifi_left_on_is_said_in_words,
        a_double_feed_is_an_error_and_its_sheet_is_not_handed_on,
        no_scan_without_the_double_feed_detection_asked_for,
        a_scanner_that_is_busy_for_a_moment_is_waited_for,
        too_little_paper_is_an_empty_feeder,
        waits_for_an_image_that_is_not_there_yet,
        a_change_reported_first_is_no_error,
        lost_image_data_is_an_error_and_never_a_shorter_page,
        after_a_timeout_nothing_more_is_sent,
        stopping_keeps_the_sheets_that_are_done,
        a_resolution_the_scanner_does_not_have,
        the_long_status_has_the_button_and_the_wifi,
        a_scanner_that_only_knows_the_short_status,
        signs_in_so_that_the_panel_unlocks_its_button,
        waits_for_a_scanner_that_just_woke_up,
        a_scanner_without_profiles_or_panel_still_scans,
        drops_what_a_program_before_left_unread,
        colours_in_every_order_a_scanner_may_want,
        an_s1500_is_asked_for_the_short_status_and_tells_of_its_button_twice,
        an_s500_has_nothing_to_notice_double_feeds_with,
    ] {
        again();
    }
    crate::fake::BEHIND_DRIVER.set(false);
}
