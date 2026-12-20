//! The iX1300 against the test scanner in its iX1300 mode, which follows ix1300-wifi's
//! `PROTOCOL.md` (sections 2 to 9): search, the reservation with the registered host ID, the
//! keep-alive, PC and button scans from the top chute and the front slot, and the errors.

use std::net::{Ipv4Addr, SocketAddr};
use std::time::Duration;

use lectoscan_net::fake::ix1300::{HOST_ID, SERIAL};
use lectoscan_net::fake::{FakeHandle, FakeModel, FakeReply, FakeScanner};
use lectoscan_net::{
    Endpoint, Error, Identity, ScanSettings, Session, Trigger, find_scanners, wait_for_button,
};
use lectoscan_proto::image::jpeg_size;
use lectoscan_proto::model::IX1300;
use lectoscan_proto::scsi::Side;

fn identity() -> Identity {
    Identity {
        // Lectoscan's own ID: never sent to the iX1300, which takes the registered one
        host_id: 0x1122334455667788u64.to_be_bytes(),
        host_mac: [2, 0, 0, 0, 0, 1],
        // 0: any free port, so parallel tests do not share the trigger port
        host_port: 0,
        user_id: String::new(),
        prof_id: String::new(),
    }
}

async fn fake() -> (Endpoint, FakeHandle) {
    FakeScanner::start_as(FakeModel::Ix1300).await
}

fn settings(duplex: bool) -> ScanSettings {
    ScanSettings {
        color: true,
        dpi: 300,
        duplex,
        double_feed: true,
    }
}

fn ops(h: &FakeHandle) -> Vec<u8> {
    h.cdbs().iter().map(|c| c[0]).collect()
}

/// The data-out bytes of the last command starting with `op`.
fn out_of(h: &FakeHandle, op: u8) -> Vec<u8> {
    h.frames()
        .into_iter()
        .rev()
        .find(|(scan, f)| *scan && f.get(48) == Some(&op))
        .map(|(_, f)| f[64..].to_vec())
        .unwrap()
}

#[tokio::test]
async fn the_search_finds_the_ix1300_and_it_is_supported() {
    let (ep, h) = fake().await;
    let t = SocketAddr::from((Ipv4Addr::LOCALHOST, ep.discovery_port));
    let found = find_scanners(&[t], Duration::from_millis(500)).await;
    assert_eq!(found.len(), 1, "{found:?}");
    let r = &found[0].reply;
    assert_eq!(r.model.as_deref(), Some("ScanSnap iX1300"));
    assert_eq!(r.known_model(), Some(&IX1300));
    assert!(found[0].supported());
    assert_eq!(r.serial().as_deref(), Some(SERIAL));
    // with a scanner password it is found, but not supported yet
    h.answer_as(&[FakeReply::Ix1300]);
    let found = find_scanners(&[t], Duration::from_millis(500)).await;
    assert!(!found[0].supported());
}

#[tokio::test]
async fn opening_reads_the_registered_host_id_and_reserves_with_it() {
    let (ep, h) = fake().await;
    let s = Session::open(ep, identity()).await.unwrap();
    assert_eq!(s.model(), &IX1300);
    let d = s.device().unwrap();
    assert_eq!(
        (d.product.as_str(), d.revision.as_str()),
        ("ScanSnap iX1300", "0J00")
    );
    assert!(s.listens_for_button());
    // INQUIRY and C2 before the reservation, nothing else
    assert_eq!(ops(&h), [0x12, 0xC2]);
    let r = h.ix1300_reservations();
    assert_eq!(r.len(), 1);
    let r = &r[0];
    assert_eq!(&r[4..8], b"VENS");
    assert_eq!(r[8..12], [0, 0, 0, 0x11]);
    assert_eq!(r[16..22], [2, 0, 0, 0, 0, 1], "host MAC");
    assert_eq!(r[32..35], [0x00, 0x10, 30], "interface version, 30 s");
    assert_eq!(r[36..44], [0; 8], "mode 0, no password");
    assert_eq!(r[44..48], [127, 0, 0, 1]);
    assert_eq!(r[108..116], HOST_ID, "the registered ID, not our own");
    let target = h.ix1300_trigger_target().unwrap();
    let port = u32::from_be_bytes([r[48], r[49], r[50], r[51]]);
    assert_eq!(port, u32::from(target.port()));
    assert!(h.ix1300_reserved());
    // the keep-alive starts at once
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(h.ix1300_keepalives() >= 1);
    s.close().await.unwrap();
    assert!(!h.ix1300_reserved(), "closing releases the scanner");
    assert_eq!(h.ix1300_releases(), 1);
}

#[tokio::test]
async fn a_scanner_never_set_up_with_scansnap_home_says_so() {
    let (ep, h) = fake().await;
    h.ix1300_host_id(None);
    let e = Session::open(ep, identity()).await.unwrap_err();
    assert!(matches!(e, Error::NoHostId), "{e:?}");
    assert!(e.to_string().contains("ScanSnap Home"), "{e}");
    assert!(h.ix1300_reservations().is_empty(), "nothing reserved");
    // the check of the setup step says the same
    let e = lectoscan_net::ix1300::check(ep, &identity())
        .await
        .unwrap_err();
    assert!(matches!(e, Error::NoHostId), "{e:?}");
}

#[tokio::test]
async fn another_holder_is_busy() {
    let (ep, h) = fake().await;
    h.ix1300_occupied(true);
    let e = Session::open(ep, identity()).await.unwrap_err();
    assert!(matches!(e, Error::Busy), "{e:?}");
    h.ix1300_occupied(false);
    let device = lectoscan_net::ix1300::check(ep, &identity()).await.unwrap();
    assert_eq!(device.unwrap().product, "ScanSnap iX1300");
    assert!(!h.ix1300_reserved(), "the check releases it again");
}

#[tokio::test]
async fn a_password_is_not_supported_yet() {
    let (ep, h) = fake().await;
    h.answer_as(&[FakeReply::Ix1300]);
    let e = Session::open(ep, identity()).await.unwrap_err();
    assert!(
        matches!(
            e,
            Error::NotSupported {
                what: "a scanner password",
                ..
            }
        ),
        "{e:?}"
    );
    assert!(h.cdbs().is_empty(), "nothing sent");
}

#[tokio::test]
async fn a_duplex_scan_follows_section_8_1_and_fixes_the_padded_heights() {
    let (ep, h) = fake().await;
    let mut s = Session::open(ep, identity()).await.unwrap();
    h.pages(2);
    h.jpeg_chunks(3);
    let pages = s.scan(settings(true), Trigger::Pc).await.unwrap();
    assert_eq!(pages.len(), 4);
    let sides: Vec<(u32, Side)> = pages.iter().map(|p| (p.sheet, p.side)).collect();
    assert_eq!(
        sides,
        [
            (1, Side::Front),
            (1, Side::Back),
            (2, Side::Front),
            (2, Side::Back)
        ]
    );
    for p in &pages {
        // the fake pads every JPEG by 300 lines, the pixel size names the real height
        assert_eq!(jpeg_size(&p.jpeg), Some((2608, 832)));
        assert_eq!((p.width, p.height), (2608, 832));
        assert_eq!(p.jpeg.get(..2), Some(&[0xff, 0xd8][..]));
    }
    assert_eq!(h.ix1300_pixel_reads(), [0, 1, 2, 3], "page IDs per side");
    assert_eq!(h.out_of_order(), 0, "page and sequence IDs as asked for");
    let job: Vec<u8> = ops(&h)
        .into_iter()
        .skip(2) // INQUIRY and C2 of the open
        .filter(|&o| o != 0x28 && o != 0x03)
        .collect();
    assert_eq!(
        job,
        [0xC2, 0xD8, 0xE9, 0xD4, 0xC2, 0xD5, 0xE0, 0xE0, 0xE0, 0xD6]
    );
    // the tested top chute values at 300 dpi (PROTOCOL.md 8.2)
    assert_eq!(
        out_of(&h, 0xE9)[..14],
        [
            0x01, 0x2C, 0x01, 0x2C, 0, 0, 0x28, 0x80, 0, 0, 0x43, 0x50, 0x05, 0
        ]
    );
    let d4 = out_of(&h, 0xD4);
    assert_eq!(d4[..7], [0x00, 0x03, 0x01, 0x01, 0x88, 0x00, 0xC1]);
    assert_eq!(d4[32 + 6..32 + 9], [0x05, 0x82, 0x0D]);
    // the READ CDB of PROTOCOL.md 8.3
    let read = h
        .cdbs()
        .into_iter()
        .find(|c| c[0] == 0x28 && c[2] == 0 && c[5] == 0x80 && c[10] == 3)
        .unwrap();
    assert_eq!(read, [0x28, 0, 0, 0, 0, 0x80, 0x30, 0, 0, 0, 3, 0]);
    s.close().await.unwrap();
}

#[tokio::test]
async fn a_simplex_scan_keeps_the_fronts() {
    let (ep, h) = fake().await;
    let mut s = Session::open(ep, identity()).await.unwrap();
    h.pages(2);
    let pages = s.scan(settings(false), Trigger::Pc).await.unwrap();
    assert_eq!(pages.len(), 2);
    assert!(pages.iter().all(|p| p.side == Side::Front));
    s.close().await.unwrap();
}

#[tokio::test]
async fn a_sheet_in_the_front_slot_gets_the_return_path_values() {
    let (ep, h) = fake().await;
    let mut s = Session::open(ep, identity()).await.unwrap();
    h.pages(1);
    h.ix1300_front_slot(true);
    let pages = s.scan(settings(true), Trigger::Pc).await.unwrap();
    assert_eq!(pages.len(), 2);
    assert_eq!(out_of(&h, 0xE9)[8..12], [0, 0, 0x44, 0x10]);
    let d4 = out_of(&h, 0xD4);
    assert_eq!((d4[1], d4[4]), (0x06, 0x00));
    s.close().await.unwrap();
}

#[tokio::test]
async fn no_paper_starts_no_job() {
    let (ep, h) = fake().await;
    let mut s = Session::open(ep, identity()).await.unwrap();
    h.pages(0);
    let e = s.scan(settings(true), Trigger::Pc).await.unwrap_err();
    assert!(matches!(e, Error::FeederEmpty), "{e:?}");
    assert!(!ops(&h).contains(&0xD5), "{:02x?}", ops(&h));
    s.close().await.unwrap();
}

#[tokio::test]
async fn double_feed_detection_off_and_a_jam() {
    let (ep, h) = fake().await;
    let mut s = Session::open(ep, identity()).await.unwrap();
    h.pages(1);
    let off = ScanSettings {
        double_feed: false,
        ..settings(true)
    };
    s.scan(off, Trigger::Pc).await.unwrap();
    assert_eq!(out_of(&h, 0xD4)[4], 0x00);
    h.pages(3);
    h.jam_after(2);
    match s.scan(settings(true), Trigger::Pc).await.unwrap_err() {
        Error::Partial { pages, cause } => {
            assert_eq!(pages.len(), 2, "the first sheet is kept");
            assert!(matches!(*cause, Error::Scanner(s) if s.is_paper_jam()));
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(ops(&h).last(), Some(&0xD6), "the job is ended");
    // a double feed with the detection on
    h.pages(2);
    h.double_feed_after(1);
    let e = s.scan(settings(true), Trigger::Pc).await.unwrap_err();
    assert!(
        matches!(e, Error::Scanner(s) if s.is_double_feed()),
        "{e:?}"
    );
    s.close().await.unwrap();
}

#[tokio::test]
async fn the_scan_button_arrives_as_a_trigger_and_counts_once() {
    let (ep, h) = fake().await;
    let mut s = Session::open(ep, identity()).await.unwrap();
    h.button_after(Duration::from_millis(100));
    tokio::time::timeout(
        Duration::from_secs(3),
        wait_for_button(&mut s, Duration::from_millis(20)),
    )
    .await
    .unwrap()
    .unwrap();
    // the two repeats of the same press do not count again
    tokio::time::sleep(Duration::from_millis(250)).await;
    assert!(!s.take_button_press());
    h.pages(1);
    let pages = s.scan(settings(true), Trigger::Button).await.unwrap();
    assert_eq!(pages.len(), 2);
    // a long press is a press too
    h.ix1300_long_press_after(Duration::from_millis(50));
    tokio::time::timeout(
        Duration::from_secs(3),
        wait_for_button(&mut s, Duration::from_millis(20)),
    )
    .await
    .unwrap()
    .unwrap();
    s.close().await.unwrap();
}

#[tokio::test]
async fn the_power_off_notice_ends_the_session() {
    let (ep, h) = fake().await;
    let mut s = Session::open(ep, identity()).await.unwrap();
    assert!(s.status().await.is_ok());
    h.ix1300_power_off_after(Duration::ZERO);
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    loop {
        match s.status().await {
            Err(Error::Unreachable(_)) => break,
            Ok(_) => assert!(tokio::time::Instant::now() < deadline, "still open"),
            Err(e) => panic!("{e:?}"),
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    drop(s);
}

#[tokio::test]
async fn the_status_has_paper_but_no_button_bits_and_no_host_id() {
    let (ep, h) = fake().await;
    let mut s = Session::open(ep, identity()).await.unwrap();
    h.pages(1);
    let st = s.status().await.unwrap();
    assert!(st.paper_loaded());
    assert!(!st.button_requested());
    assert_eq!(st.0[0x20..0x28], [0; 8]);
    h.pages(0);
    assert!(!s.status().await.unwrap().paper_loaded());
    assert!(matches!(
        s.read_counters().await,
        Err(Error::NotSupported {
            what: "page counters",
            ..
        })
    ));
    s.close().await.unwrap();
}

#[tokio::test]
async fn a_second_session_after_closing_reserves_again() {
    let (ep, h) = fake().await;
    let s = Session::open(ep, identity()).await.unwrap();
    s.close().await.unwrap();
    // the model seen last is used when the scanner does not answer the search
    h.answer_as(&[]);
    let mut s = Session::open_as(ep, identity(), Some(&IX1300))
        .await
        .unwrap();
    assert_eq!(h.ix1300_reservations().len(), 2);
    h.pages(1);
    assert_eq!(s.scan(settings(true), Trigger::Pc).await.unwrap().len(), 2);
    s.close().await.unwrap();
}
