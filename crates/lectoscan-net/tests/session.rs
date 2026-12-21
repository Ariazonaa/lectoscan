use std::time::Duration;

use lectoscan_net::fake::{FakeHandle, FakeScanner};
use lectoscan_net::{Endpoint, Error, Identity, Page, Session, Trigger};
use lectoscan_proto::ScanMode;
use lectoscan_proto::scsi::{Side, cdb};

fn identity() -> Identity {
    Identity {
        host_id: 0x1122334455667788u64.to_be_bytes(),
        host_mac: [2, 0, 0, 0, 0, 1],
        host_port: 55265,
        user_id: "u1".into(),
        prof_id: "p1".into(),
    }
}

async fn open() -> (Endpoint, FakeHandle, Session) {
    let (ep, h) = FakeScanner::start().await;
    let s = Session::open(ep, identity()).await.unwrap();
    (ep, h, s)
}

/// The JPEG the fake serves for `chunks` READ chunks.
fn fake_jpeg(chunks: u8) -> Vec<u8> {
    let mut j = vec![0xff, 0xd8, 0xff, 0xe0];
    for i in 0..chunks {
        j.extend_from_slice(&[0x11 + i; 32]);
    }
    j.extend_from_slice(&[0xff, 0xd9]);
    j
}

fn count(h: &FakeHandle, op: u8) -> usize {
    h.cdbs().iter().filter(|c| c[0] == op).count()
}

const MODE: ScanMode = ScanMode::Color300Duplex;

#[tokio::test]
async fn open_follows_spike_order() {
    let (_ep, h, _s) = open().await;
    assert_eq!(
        h.control_cmds(),
        vec![
            (0x41, Some(0x0410)),
            (0x12, None),
            (0x12, None),
            (0x11, None),
            (0x13, None),
            (0x11, None),
            (0x41, Some(0x0210)),
            (0x41, Some(0x0100)),
            (0x30, None),
        ]
    );
    assert_eq!(
        h.cdbs(),
        vec![
            cdb::inquiry(),
            cdb::e7(),
            cdb::vpd_f0(),
            cdb::status(0x30),
            cdb::status(0x20)
        ]
    );
}

#[tokio::test]
async fn two_sheets_give_four_pages() {
    let (_ep, h, mut s) = open().await;
    h.pages(2);
    let pages = s.scan(MODE, Trigger::Pc).await.unwrap();
    let got: Vec<(Side, u32)> = pages.iter().map(|p| (p.side, p.sheet)).collect();
    assert_eq!(
        got,
        vec![
            (Side::Front, 1),
            (Side::Back, 1),
            (Side::Front, 2),
            (Side::Back, 2)
        ]
    );
    for Page {
        jpeg,
        width,
        height,
        ..
    } in &pages
    {
        assert_eq!(jpeg, &fake_jpeg(1));
        assert_eq!((*width, *height), (2608, 832));
    }
    let select = h
        .control_cmds()
        .iter()
        .filter(|c| **c == (0x41, Some(0x0610)))
        .count();
    assert_eq!(select, 1);
    let ops: Vec<u8> = h.cdbs().iter().skip(5).map(|c| c[0]).collect();
    assert_eq!(ops[..7], [0xD5, 0xF1, 0xD8, 0xE9, 0xD4, 0xD5, 0xE0]);
    assert_eq!(*ops.last().unwrap(), 0xD6);
    assert_eq!(h.pages_left(), 0);
}

#[tokio::test]
async fn button_scan_sends_no_select_profile() {
    let (_ep, h, mut s) = open().await;
    let pages = s.scan(MODE, Trigger::Button).await.unwrap();
    assert_eq!(pages.len(), 2);
    assert!(!h.control_cmds().contains(&(0x41, Some(0x0610))));
}

#[tokio::test]
async fn empty_feeder_closes_session() {
    let (_ep, h, mut s) = open().await;
    h.pages(0);
    let e = s.scan(MODE, Trigger::Pc).await.unwrap_err();
    assert!(matches!(e, Error::FeederEmpty), "{e:?}");
    assert_eq!(h.cdbs().last().unwrap(), &cdb::release());
}

#[tokio::test]
async fn feeder_empty_after_sheets_is_done() {
    let (_ep, h, mut s) = open().await;
    h.pages(1);
    let pages = s.scan(MODE, Trigger::Button).await.unwrap();
    assert_eq!(pages.len(), 2);
    assert_eq!(count(&h, 0xE0), 2);
}

#[tokio::test]
async fn refilled_feeder_gives_the_sheet_counts_in_turn() {
    let (_ep, h, mut s) = open().await;
    h.refill(&[1, 3]);
    let mut got = Vec::new();
    for _ in 0..3 {
        got.push(s.scan(MODE, Trigger::Pc).await.unwrap().len());
    }
    assert_eq!(got, [2, 6, 2]);
    assert_eq!(h.pages_left(), 3);
}

#[tokio::test]
async fn multi_chunk_jpeg_is_reassembled() {
    let (_ep, h, mut s) = open().await;
    h.jpeg_chunks(3);
    let pages = s.scan(MODE, Trigger::Button).await.unwrap();
    assert_eq!(pages.len(), 2);
    for p in &pages {
        assert_eq!(p.jpeg, fake_jpeg(3));
    }
    let front: Vec<u8> = h
        .cdbs()
        .iter()
        .filter(|c| c[0] == 0x28 && c[2] == 0 && c[10] == 0 && c[3] == 2)
        .map(|c| c[11])
        .collect();
    assert_eq!(front, vec![0, 1, 2]);
}

#[tokio::test(start_paused = true)]
async fn stalled_feed_times_out_and_releases_on_fresh_channel() {
    let (_ep, h, mut s) = open().await;
    h.stall_on(0xE0);
    let e = s.scan(MODE, Trigger::Button).await.unwrap_err();
    assert!(matches!(e, Error::Timeout(_)), "{e:?}");
    let cdbs = h.cdbs();
    assert_eq!(h.max_scan_connections(), 1, "old socket must close first");
    let e0 = cdbs.iter().position(|c| c[0] == 0xE0).unwrap();
    // new channel: init again, then D6
    let tail: Vec<Vec<u8>> = cdbs[e0 + 1..].to_vec();
    assert_eq!(
        tail,
        vec![
            cdb::inquiry(),
            cdb::e7(),
            cdb::vpd_f0(),
            cdb::status(0x30),
            cdb::status(0x20),
            cdb::release()
        ]
    );
}

#[tokio::test]
async fn dropped_scan_releases_before_next_scan() {
    let (_ep, h, mut s) = open().await;
    h.stall_on(0xF1);
    let r = tokio::time::timeout(Duration::from_millis(400), s.scan(MODE, Trigger::Button)).await;
    assert!(r.is_err(), "scan should hang on F1");
    h.clear_stall();
    let before = h.cdbs().len();
    let pages = s.scan(MODE, Trigger::Button).await.unwrap();
    assert_eq!(pages.len(), 2);
    let after: Vec<u8> = h.cdbs()[before..].iter().map(|c| c[0]).collect();
    let d6 = after.iter().position(|&o| o == 0xD6).unwrap();
    let d5 = after.iter().position(|&o| o == 0xD5).unwrap();
    assert!(d6 < d5, "{after:02x?}");
    assert!(after[..d6].contains(&0x12), "channel rebuilt first");
}

#[tokio::test]
async fn rejected_registration_is_busy() {
    let (ep, h) = FakeScanner::start().await;
    h.reject_registration();
    let e = Session::open(ep, identity()).await.unwrap_err();
    assert!(matches!(e, Error::Busy), "{e:?}");
}

#[tokio::test]
async fn not_selected_on_panel_is_reported() {
    let (ep, h) = FakeScanner::start().await;
    h.not_selected();
    let e = Session::open(ep, identity()).await.unwrap_err();
    assert!(matches!(e, Error::NotSelected), "{e:?}");
    assert!(e.to_string().contains("Lectoscan"), "{e}");
}

#[tokio::test]
async fn status_reports_paper() {
    let (_ep, h, mut s) = open().await;
    assert!(s.status().await.unwrap().paper_loaded());
    h.pages(0);
    assert!(!s.status().await.unwrap().paper_loaded());
}

#[tokio::test]
async fn close_releases_an_open_job() {
    let (_ep, h, mut s) = open().await;
    h.stall_on(0xF1);
    let r = tokio::time::timeout(Duration::from_millis(400), s.scan(MODE, Trigger::Button)).await;
    assert!(r.is_err(), "scan should hang on F1");
    h.clear_stall();
    s.close().await.unwrap();
    let ops: Vec<u8> = h.cdbs().iter().map(|c| c[0]).collect();
    let d5 = ops.iter().position(|&o| o == 0xD5).unwrap();
    assert_eq!(
        ops[d5..].iter().filter(|&&o| o == 0xD6).count(),
        1,
        "{ops:02x?}"
    );
}

#[tokio::test]
async fn close_without_job_sends_nothing() {
    let (_ep, h, s) = open().await;
    let before = h.cdbs().len();
    s.close().await.unwrap();
    assert_eq!(h.cdbs().len(), before);
}

#[tokio::test]
async fn sides_are_read_alternately_with_unequal_chunks() {
    let (_ep, h, mut s) = open().await;
    h.jpeg_chunks(3);
    h.jpeg_chunks_back(1);
    let pages = s.scan(MODE, Trigger::Button).await.unwrap();
    assert_eq!(pages.len(), 2);
    assert_eq!(pages[0].side, Side::Front);
    assert_eq!(pages[0].jpeg, fake_jpeg(3));
    assert_eq!(pages[1].side, Side::Back);
    assert_eq!(pages[1].jpeg, fake_jpeg(1));
    assert_eq!(h.out_of_order(), 0, "front 0, back 0, front 1, front 2");
    let reads: Vec<(u8, u8)> = h
        .cdbs()
        .iter()
        .filter(|c| c[0] == 0x28 && c[2] == 0)
        .map(|c| (c[10], c[11]))
        .collect();
    assert_eq!(reads, vec![(0, 0), (1, 0), (0, 1), (0, 2)]);
}

#[tokio::test]
async fn jam_on_second_sheet_keeps_the_first() {
    let (_ep, h, mut s) = open().await;
    h.pages(2);
    h.jam_on_sheet(2);
    let e = s.scan(MODE, Trigger::Button).await.unwrap_err();
    match e {
        Error::Partial { pages, cause } => {
            assert_eq!(pages.len(), 2);
            assert!(pages.iter().all(|p| p.sheet == 1));
            assert!(
                matches!(*cause, Error::Scanner(ref sn) if (sn.key, sn.asc, sn.ascq) == (3, 0x80, 0x01)),
                "{cause:?}"
            );
        }
        other => panic!("expected Partial, got {other:?}"),
    }
    assert_eq!(h.cdbs().last(), Some(&cdb::release()));
}

#[tokio::test]
async fn pages_are_handed_over_sheet_by_sheet_while_the_scan_runs() {
    let (_ep, h, mut s) = open().await;
    h.pages(3);
    let mut got: Vec<(Side, u32, u32)> = Vec::new();
    s.scan_each(MODE, Trigger::Pc, |p| {
        // the scanner has fed no further than the sheet of this page
        got.push((p.side, p.sheet, h.sheets_fed()));
    })
    .await
    .unwrap();
    assert_eq!(
        got,
        vec![
            (Side::Front, 1, 1),
            (Side::Back, 1, 1),
            (Side::Front, 2, 2),
            (Side::Back, 2, 2),
            (Side::Front, 3, 3),
            (Side::Back, 3, 3),
        ]
    );
    assert_eq!(h.cdbs().last(), Some(&cdb::release()));
}

#[tokio::test]
async fn a_jam_after_handed_over_pages_is_the_plain_cause() {
    let (_ep, h, mut s) = open().await;
    h.pages(2);
    h.jam_on_sheet(2);
    let mut got = 0;
    let e = s
        .scan_each(MODE, Trigger::Button, |_| got += 1)
        .await
        .unwrap_err();
    assert_eq!(got, 2);
    assert!(matches!(e, Error::Scanner(_)), "{e:?}");
    assert_eq!(h.cdbs().last(), Some(&cdb::release()));
}

#[tokio::test]
async fn jam_on_first_sheet_is_a_plain_error() {
    let (_ep, h, mut s) = open().await;
    h.pages(1);
    h.jam_on_sheet(1);
    let e = s.scan(MODE, Trigger::Button).await.unwrap_err();
    assert!(matches!(e, Error::Scanner(_)), "{e:?}");
}

#[tokio::test]
async fn double_feed_keeps_the_sheets_before_it() {
    let (_ep, h, mut s) = open().await;
    h.pages(4);
    h.double_feed_after(3);
    let e = s.scan(MODE, Trigger::Pc).await.unwrap_err();
    match e {
        Error::Partial { pages, cause } => {
            // sheets 1 and 2, both sides; nothing of the sheets pulled in together
            assert_eq!(
                pages.iter().map(|p| p.sheet).collect::<Vec<_>>(),
                vec![1, 1, 2, 2]
            );
            assert!(
                matches!(*cause, Error::Scanner(ref sn) if sn.is_double_feed()),
                "{cause:?}"
            );
            assert!(cause.to_string().contains("3/80/07"), "{cause}");
        }
        other => panic!("expected Partial, got {other:?}"),
    }
    // asked for the reason, then the job is released
    let cdbs = h.cdbs();
    assert_eq!(cdbs.last(), Some(&cdb::release()));
    assert_eq!(cdbs[cdbs.len() - 2], cdb::request_sense());
    // the status showed the double feed until the release, not after it
    assert!(!s.status().await.unwrap().double_feed());
}

/// The out bytes of the scan-channel frames whose CDB starts with `op`.
fn out_of(h: &FakeHandle, op: u8) -> Vec<Vec<u8>> {
    h.frames()
        .into_iter()
        .filter(|(scan, f)| *scan && f.get(48) == Some(&op))
        .map(|(_, f)| f.get(64..).unwrap_or_default().to_vec())
        .collect()
}

#[tokio::test]
async fn an_overlap_in_the_status_keeps_the_sheet_and_stops() {
    // the iX1600 reads the sheet to the end and reports the overlap only in its status
    let (_ep, h, mut s) = open().await;
    h.pages(3);
    h.overlap_after(2);
    let polls = count(&h, 0xC2);
    let e = s.scan(MODE, Trigger::Pc).await.unwrap_err();
    match e {
        Error::Partial { pages, cause } => {
            // sheet 2 was read completely and stays, sheet 3 is not fed
            assert_eq!(
                pages.iter().map(|p| p.sheet).collect::<Vec<_>>(),
                vec![1, 1, 2, 2]
            );
            assert!(matches!(*cause, Error::Overlap { code: 0x55 }), "{cause:?}");
            assert!(cause.to_string().contains("double feed"), "{cause}");
        }
        other => panic!("expected Partial, got {other:?}"),
    }
    assert_eq!(count(&h, 0xE0), 2, "no sheet fed after the overlap");
    // as ScanSnap Home: the status after each sheet, EE with the error code, then the release
    let cdbs = h.cdbs();
    let n = cdbs.len();
    assert_eq!(cdbs[n - 3], cdb::status(0x20));
    assert_eq!(cdbs[n - 2], cdb::acknowledge_error());
    assert_eq!(cdbs[n - 1], cdb::release());
    assert_eq!(count(&h, 0xC2) - polls, 2, "status after each sheet");
    assert_eq!(out_of(&h, 0xEE), vec![vec![0, 0, 0, 0x55, 0, 0, 0, 0]]);
}

#[tokio::test]
async fn an_overlap_on_the_only_sheet_keeps_its_pages() {
    let (_ep, h, mut s) = open().await;
    h.pages(1);
    h.overlap_after(1);
    let e = s.scan(MODE, Trigger::Button).await.unwrap_err();
    match e {
        Error::Partial { pages, cause } => {
            assert_eq!(pages.len(), 2, "both sides of the sheet");
            assert!(matches!(*cause, Error::Overlap { .. }), "{cause:?}");
        }
        other => panic!("expected Partial, got {other:?}"),
    }
}

#[tokio::test]
async fn the_status_flag_left_from_an_overlap_does_not_stop_the_next_scan() {
    // the iX1600 keeps the flag after the release (seen in a capture); a new sheet clears it
    let (_ep, h, mut s) = open().await;
    h.pages(1);
    h.overlap_after(1);
    assert!(s.scan(MODE, Trigger::Pc).await.is_err());
    assert!(
        s.status().await.unwrap().double_feed(),
        "still shown after D6"
    );
    h.pages(2);
    let pages = s.scan(MODE, Trigger::Pc).await.unwrap();
    assert_eq!(pages.len(), 4);
}

#[tokio::test]
async fn without_detection_no_status_is_asked_between_sheets() {
    let (_ep, h, mut s) = open().await;
    h.pages(2);
    h.overlap_after(1);
    let before = count(&h, 0xC2);
    let off = lectoscan_proto::ScanSettings {
        double_feed: false,
        ..lectoscan_proto::ScanSettings::DEFAULT
    };
    let pages = s.scan(off, Trigger::Pc).await.unwrap();
    assert_eq!(pages.len(), 4, "the overlap goes through unnoticed");
    assert_eq!(count(&h, 0xC2), before);
    assert_eq!(count(&h, 0xEE), 0);
}

#[tokio::test]
async fn double_feed_on_the_first_sheet_is_a_plain_error() {
    let (_ep, h, mut s) = open().await;
    h.pages(2);
    h.double_feed_after(1);
    let e = s.scan(MODE, Trigger::Pc).await.unwrap_err();
    assert!(
        matches!(e, Error::Scanner(ref sn) if sn.is_double_feed()),
        "{e:?}"
    );
    assert_eq!(h.cdbs().last(), Some(&cdb::release()));
}

#[tokio::test]
async fn double_feed_when_feeding_is_reported_too() {
    // the scanner may refuse the feed itself rather than the read
    let (_ep, h, mut s) = open().await;
    h.pages(1);
    h.fail_on(
        &[0xE0],
        [
            0xf0, 0, 0x03, 0, 0, 0, 0, 0x0a, 0, 0, 0, 0, 0x80, 0x07, 0, 0, 0, 0,
        ],
    );
    let e = s.scan(MODE, Trigger::Pc).await.unwrap_err();
    assert!(
        matches!(e, Error::Scanner(ref sn) if sn.is_double_feed()),
        "{e:?}"
    );
}

#[tokio::test]
async fn the_mode_block_switches_double_feed_detection() {
    let (_ep, h, mut s) = open().await;
    h.pages(2);
    s.scan(MODE, Trigger::Pc).await.unwrap();
    let on = h.mode_block().unwrap();
    assert_eq!(on, ScanMode::Color300Duplex.mode_block().to_vec());
    assert_eq!(on[4], 0xD0);

    // off: the sheets pulled in together go through as one, unnoticed
    h.pages(3);
    h.double_feed_after(1);
    let off = lectoscan_proto::ScanSettings {
        double_feed: false,
        ..lectoscan_proto::ScanSettings::DEFAULT
    };
    let pages = s.scan(off, Trigger::Pc).await.unwrap();
    assert_eq!(h.mode_block().unwrap()[4], 0);
    assert_eq!(
        pages.len(),
        4,
        "two sheets read, the third went with the first"
    );
}

#[tokio::test]
async fn simplex_keeps_only_front_sides() {
    let (_ep, h, mut s) = open().await;
    h.pages(2);
    let settings = lectoscan_proto::ScanSettings {
        duplex: false,
        ..lectoscan_proto::ScanSettings::DEFAULT
    };
    let pages = s.scan(settings, Trigger::Button).await.unwrap();
    assert_eq!(pages.len(), 2);
    assert!(pages.iter().all(|p| p.side == Side::Front));
    assert_eq!(
        pages.iter().map(|p| p.sheet).collect::<Vec<_>>(),
        vec![1, 2]
    );
}

#[tokio::test]
async fn too_tall_jpeg_header_is_fixed_from_the_image_info() {
    let (_ep, h, mut s) = open().await;
    h.jpeg_sof_height(8912);
    let pages = s.scan(MODE, Trigger::Button).await.unwrap();
    for p in &pages {
        assert_eq!(p.height, 832);
        let i = p.jpeg.windows(2).position(|w| w == [0xff, 0xc0]).unwrap();
        assert_eq!(u16::from_be_bytes([p.jpeg[i + 5], p.jpeg[i + 6]]), 832);
    }
}

const JAM: [u8; 18] = [
    0xf0, 0, 0x03, 0, 0, 0, 0, 0x0a, 0, 0, 0, 0, 0x80, 0x01, 0, 0, 0, 0,
];

#[tokio::test]
async fn non_zero_status_on_setup_commands_is_an_error_and_releases() {
    for op in [0xD5u8, 0xF1, 0xD8, 0xE9, 0xD4] {
        let (_ep, h, mut s) = open().await;
        h.fail_on(&[op], JAM);
        let e = s.scan(MODE, Trigger::Button).await.unwrap_err();
        assert!(matches!(e, Error::Scanner(_)), "{op:02x}: {e:?}");
        assert_eq!(h.cdbs().last(), Some(&cdb::release()), "{op:02x}");
    }
}

#[tokio::test]
async fn failing_image_info_is_an_error_not_zero_size() {
    let (_ep, h, mut s) = open().await;
    h.fail_on(&[0x28, 0x00, 0x80], JAM);
    let e = s.scan(MODE, Trigger::Button).await.unwrap_err();
    assert!(matches!(e, Error::Scanner(_)), "{e:?}");
    assert_eq!(h.cdbs().last(), Some(&cdb::release()));
}

#[tokio::test]
async fn more_chunks_on_the_back_than_on_the_front() {
    let (_ep, h, mut s) = open().await;
    h.jpeg_chunks(1);
    h.jpeg_chunks_back(3);
    let pages = s.scan(MODE, Trigger::Button).await.unwrap();
    assert_eq!(pages[0].jpeg, fake_jpeg(1));
    assert_eq!(pages[1].jpeg, fake_jpeg(3));
    let reads: Vec<(u8, u8)> = h
        .cdbs()
        .iter()
        .filter(|c| c[0] == 0x28 && c[2] == 0)
        .map(|c| (c[10], c[11]))
        .collect();
    assert_eq!(reads, vec![(0, 0), (1, 0), (1, 1), (1, 2)]);
}

#[test]
fn double_feed_has_a_plain_message() {
    let mut d = JAM;
    d[13] = 0x07;
    let m = Error::Scanner(lectoscan_proto::scsi::parse_sense(&d).unwrap()).to_string();
    assert!(m.contains("double feed"), "{m}");
    assert!(m.contains("3/80/07"), "{m}");
}

#[test]
fn jam_has_a_plain_message() {
    let sense = lectoscan_proto::scsi::parse_sense(&JAM).unwrap();
    assert!(sense.is_paper_jam());
    let m = Error::Scanner(sense).to_string();
    assert!(m.contains("paper jam"), "{m}");
    assert!(m.contains("3/80/01"), "{m}");
}

#[tokio::test]
async fn images_set_on_the_fake_arrive_unchanged_in_sheet_order() {
    let (_ep, h, mut s) = open().await;
    let img = |n: u8| {
        let mut j = vec![0xff, 0xd8, 0xff, 0xe0, n, n, n];
        j.extend_from_slice(&[0xff, 0xd9]);
        j
    };
    h.pages(2);
    h.images(vec![img(1), img(2), img(3)], 1240, 1754);
    let pages = s.scan(MODE, Trigger::Button).await.unwrap();
    assert_eq!(pages.len(), 4);
    // front 1, back 1, front 2, back 2 cycle through the three images
    let want = [img(1), img(2), img(3), img(1)];
    for (p, w) in pages.iter().zip(want.iter()) {
        assert_eq!(&p.jpeg, w);
        assert_eq!((p.width, p.height), (1240, 1754));
    }
}

#[tokio::test]
async fn short_image_info_takes_the_size_from_the_jpeg() {
    let (_ep, h, mut s) = open().await;
    h.short_image_info();
    h.jpeg_sof_height(832);
    let pages = s.scan(MODE, Trigger::Button).await.unwrap();
    for p in &pages {
        assert_eq!((p.width, p.height), (2608, 832), "{:?}", p.side);
    }
}

#[tokio::test]
async fn short_image_info_without_size_in_the_jpeg_is_an_error() {
    let (_ep, h, mut s) = open().await;
    h.short_image_info();
    let e = s.scan(MODE, Trigger::Button).await.unwrap_err();
    assert!(
        matches!(&e, Error::Protocol(m) if m.contains("image size")),
        "{e:?}"
    );
    assert_eq!(h.cdbs().last(), Some(&cdb::release()), "session released");
}

#[tokio::test]
async fn a_feeder_that_never_runs_empty_stops_after_the_sheet_limit() {
    // a device that keeps saying "sheet fed" would otherwise fill the memory with pages
    let (_ep, h, mut s) = open().await;
    let limit = lectoscan_net::MAX_SHEETS;
    h.pages(limit + 5);
    let e = s.scan(MODE, Trigger::Button).await.unwrap_err();
    match e {
        Error::Partial { pages, cause } => {
            assert_eq!(pages.len(), 2 * limit as usize);
            assert!(matches!(*cause, Error::Protocol(_)), "{cause:?}");
        }
        other => panic!("expected Partial, got {other:?}"),
    }
    assert_eq!(h.sheets_fed(), limit, "no sheet is fed past the limit");
    assert_eq!(h.cdbs().last(), Some(&cdb::release()));
}

#[tokio::test]
async fn counters_are_read_with_d9() {
    let (_ep, h, mut s) = open().await;
    h.counters(2008, 17, 5);
    let c = s.read_counters().await.unwrap();
    assert_eq!((c.total, c.counter_b, c.counter_c), (2008, 17, 5));
    assert_eq!(h.cdbs().last().unwrap(), &cdb::counters());
    // the fake counts each sheet; a read after the scan sees it
    h.pages(2);
    s.scan(MODE, Trigger::Pc).await.unwrap();
    assert_eq!(s.read_counters().await.unwrap().total, 2010);
    s.close().await.unwrap();
}

#[tokio::test]
async fn a_short_counter_reply_is_an_error_not_a_panic() {
    let (_ep, h, mut s) = open().await;
    h.counter_reply(Some(vec![0, 0, 7, 0xd8, 0, 0]));
    assert!(matches!(s.read_counters().await, Err(Error::Protocol(_))));
    // the channel stays usable
    h.counter_reply(None);
    assert_eq!(s.read_counters().await.unwrap().total, 1234);
    s.close().await.unwrap();
}

#[tokio::test]
async fn a_refused_counter_read_reports_the_sense() {
    let (_ep, h, mut s) = open().await;
    let mut sense = [0u8; 18];
    sense[0] = 0xf0;
    sense[2] = 0x05;
    sense[7] = 0x0a;
    sense[12] = 0x20;
    h.fail_on(&[0xD9], sense);
    match s.read_counters().await {
        Err(Error::Scanner(sn)) => assert_eq!((sn.key, sn.asc), (5, 0x20)),
        other => panic!("{other:?}"),
    }
    s.close().await.unwrap();
}
