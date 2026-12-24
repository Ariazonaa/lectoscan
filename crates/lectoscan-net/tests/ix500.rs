//! The iX500 and iX100 against the fake scanner in their mode (the older `VENS` dialect, from
//! scansnack's write-ups and AirScap): search, registration with the Wi-Fi password and the
//! host ID, the Connect Application's registration, scans, the Scan button, power off.

use std::net::{Ipv4Addr, SocketAddr};
use std::time::Duration;

use lectoscan_net::fake::ix500::{SETUP_HOST_ID, SETUP_HOST_IP};
use lectoscan_net::fake::{FakeHandle, FakeModel, FakeScanner};
use lectoscan_net::ix500::Access;
use lectoscan_net::{
    Endpoint, Error, Identity, ScanSettings, Session, Trigger, Trust, find_scanners, model_at,
    wait_for_button,
};
use lectoscan_proto::ix500::{REG_NO_HOST, REG_OK, REG_UNKNOWN_HOST, ReserveMode};
use lectoscan_proto::model::{IX100, IX500, IX1300, IX1600};
use lectoscan_proto::scsi::Side;

/// Port 0: the notice listener takes a free port and announces that one, so tests can run side
/// by side.
fn identity() -> Identity {
    Identity {
        host_id: 0x1122334455667788u64.to_be_bytes(),
        host_mac: [2, 0, 0, 0, 0, 1],
        host_port: 0,
        user_id: "aaaabbbbccccddddeeeeffff00001111".into(),
        prof_id: "99998888777766665555444433332222".into(),
    }
}

fn temp(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("lectoscan-ix500-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

async fn open_with(ep: Endpoint, access: &Access) -> Result<Session, Error> {
    Session::open_full(ep, identity(), None, &Trust::none(), access).await
}

fn ops(h: &FakeHandle, skip: usize) -> Vec<u8> {
    h.cdbs().iter().skip(skip).map(|c| c[0]).collect()
}

const DUPLEX: ScanSettings = ScanSettings {
    color: true,
    dpi: 300,
    duplex: true,
    double_feed: true,
};

#[tokio::test]
async fn the_search_finds_the_ix500_and_it_is_supported() {
    let (ep, _h) = FakeScanner::start_as(FakeModel::Ix500).await;
    let t = SocketAddr::from((Ipv4Addr::LOCALHOST, ep.discovery_port));
    let found = find_scanners(&[t], Duration::from_millis(500)).await;
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].reply.model.as_deref(), Some("ScanSnap iX500"));
    assert_eq!(found[0].reply.known_model(), Some(&IX500));
    assert!(found[0].supported());
    assert_eq!(found[0].tags, vec![*b"VENS"], "it answers VENS only");
    let m = model_at(ep, [2, 0, 0, 0, 0, 1], None).await.unwrap();
    assert_eq!(m, &IX500);
}

#[tokio::test]
async fn the_session_registers_like_scansnap_home_with_the_factory_password() {
    let (ep, h) = FakeScanner::start_as(FakeModel::Ix500).await;
    let s = open_with(ep, &Access::none()).await.unwrap();
    assert_eq!(s.model(), &IX500);
    assert_eq!(s.device().unwrap().product, "ScanSnap iX500");
    let r = h.ix500_registered().unwrap();
    assert_eq!(r.mode, ReserveMode::Pc);
    assert_eq!(
        r.password.as_deref(),
        Some("0005"),
        "last four digits of TEST000005"
    );
    assert_eq!(r.host_id, SETUP_HOST_ID, "the host ID the scanner names");
    assert_eq!(r.interface_version, 6);
    assert_eq!(r.host.0, Ipv4Addr::LOCALHOST);
    assert!(
        s.registration_note()
            .unwrap()
            .contains("as ScanSnap Home does")
    );
    // one search: ssNR and VENS together
    assert!(h.probes_received().contains(b"VENS"));
    // after registering: INQUIRY and C2 0x20 on the scan channel
    assert_eq!(h.cdbs()[0][0], 0x12);
    assert_eq!(h.cdbs()[1], [0xC2, 0, 0, 0, 0, 0, 0, 0, 0x20, 0]);
    s.close().await.unwrap();
    assert_eq!(h.ix500_releases(), 1);
    assert!(h.ix500_registered().is_none());
    assert_eq!(h.ix500_foreign_frames(), 0);
}

#[tokio::test]
async fn a_duplex_scan_reads_both_sides_with_the_image_indices() {
    let (ep, h) = FakeScanner::start_as(FakeModel::Ix500).await;
    h.pages(2);
    h.tag_pages();
    let mut s = open_with(ep, &Access::none()).await.unwrap();
    let skip = h.cdbs().len();
    let pages = s.scan(DUPLEX, Trigger::Pc).await.unwrap();
    assert_eq!(pages.len(), 4);
    let sides: Vec<(u32, Side)> = pages.iter().map(|p| (p.sheet, p.side)).collect();
    assert_eq!(
        sides,
        vec![
            (1, Side::Front),
            (1, Side::Back),
            (2, Side::Front),
            (2, Side::Back)
        ]
    );
    for p in &pages {
        assert_eq!((p.width, p.height), (2608, 832));
        assert!(p.jpeg.starts_with(&[0xff, 0xd8]) && p.jpeg.ends_with(&[0xff, 0xd9]));
    }
    assert_eq!(h.out_of_order(), 0, "indices 0/1, then 2/3");
    // scansnack protocol-ix500.md "Scan sequence"
    assert_eq!(
        ops(&h, skip),
        vec![
            0xC2, 0xD5, 0xD8, 0xE9, 0xD4, 0xC2, 0x03, // job
            0xE0, 0x28, 0x03, 0x28, 0x03, 0x28, 0xC2, // sheet 1
            0xE0, 0x28, 0x03, 0x28, 0x03, 0x28, 0xC2, // sheet 2
            0xE0, 0x03, // empty
            0xD6, // release on a new connection
        ]
    );
    let cdbs = h.cdbs();
    let job = &cdbs[skip..];
    assert_eq!(job[1], [0xD5, 0, 0, 0, 8, 8]);
    assert_eq!(job[15][10], 2, "front of sheet 2: index 2");
    assert_eq!(job[17][10], 3, "back of sheet 2: index 3");
    assert_eq!(
        job[19][..],
        [0x28, 0, 0x80, 0, 0, 0x80, 0, 0, 0x20, 0, 3, 0]
    );
    let mode = h.mode_block().unwrap();
    assert_eq!(mode[4], 0xD0, "double feed detection on");
    s.close().await.unwrap();
}

#[tokio::test]
async fn simplex_keeps_the_fronts_and_multi_chunk_images_are_joined() {
    let (ep, h) = FakeScanner::start_as(FakeModel::Ix500).await;
    h.pages(1);
    h.jpeg_chunks(3);
    let mut s = open_with(ep, &Access::none()).await.unwrap();
    let settings = ScanSettings {
        duplex: false,
        double_feed: false,
        dpi: 600,
        ..DUPLEX
    };
    let pages = s.scan(settings, Trigger::Pc).await.unwrap();
    assert_eq!(pages.len(), 1);
    assert_eq!(pages[0].side, Side::Front);
    assert!(pages[0].jpeg.ends_with(&[0xff, 0xd9]));
    let mode = h.mode_block().unwrap();
    assert_eq!(
        (mode[4], mode[13], mode[40]),
        (0, 0x80, 0x0a),
        "600 dpi, detection off"
    );
    s.close().await.unwrap();
}

#[tokio::test]
async fn an_empty_feeder_and_a_jam_are_reported() {
    let (ep, h) = FakeScanner::start_as(FakeModel::Ix500).await;
    h.pages(0);
    let mut s = open_with(ep, &Access::none()).await.unwrap();
    assert!(matches!(
        s.scan(DUPLEX, Trigger::Pc).await,
        Err(Error::FeederEmpty)
    ));
    h.pages(2);
    h.jam_on_sheet(2);
    match s.scan(DUPLEX, Trigger::Pc).await {
        Err(Error::Partial { pages, cause }) => {
            assert_eq!(pages.len(), 2);
            assert!(matches!(*cause, Error::Scanner(ref sense) if sense.is_paper_jam()));
        }
        other => panic!("{other:?}"),
    }
    s.close().await.unwrap();
}

#[tokio::test]
async fn a_changed_password_has_to_be_entered() {
    let (ep, h) = FakeScanner::start_as(FakeModel::Ix500).await;
    h.ix500_password(Some("Secret12"));
    assert!(matches!(
        open_with(ep, &Access::none()).await,
        Err(Error::Password { entered: false })
    ));
    let wrong = Access::none().with_password(Some("nope".into()));
    assert!(matches!(
        open_with(ep, &wrong).await,
        Err(Error::Password { entered: true })
    ));
    let right = Access::none().with_password(Some("Secret12".into()));
    let s = open_with(ep, &right).await.unwrap();
    assert_eq!(
        h.ix500_registered().unwrap().password.as_deref(),
        Some("Secret12")
    );
    s.close().await.unwrap();
    // a scanner without a password takes a registration without one... and one with the
    // factory password as well (it does not check)
    h.ix500_password(None);
    let s = open_with(ep, &Access::none()).await.unwrap();
    s.close().await.unwrap();
}

#[tokio::test]
async fn another_computer_holding_the_scanner_is_busy() {
    let (ep, h) = FakeScanner::start_as(FakeModel::Ix500).await;
    h.ix500_busy(true);
    assert!(matches!(
        open_with(ep, &Access::none()).await,
        Err(Error::Busy)
    ));
}

#[tokio::test]
async fn unknown_host_ids_fall_back_to_the_connect_application() {
    let (ep, h) = FakeScanner::start_as(FakeModel::Ix500).await;
    // the scanner names no host and knows none of ours
    h.ix500_announce_setup(false);
    let s = open_with(ep, &Access::none()).await.unwrap();
    let tried: Vec<(ReserveMode, i32)> = h
        .ix500_attempts()
        .iter()
        .map(|(r, st)| (r.mode, *st))
        .collect();
    assert_eq!(
        tried,
        vec![
            (ReserveMode::Pc, REG_UNKNOWN_HOST), // MAC + 0000
            (ReserveMode::Pc, REG_UNKNOWN_HOST), // the identity's host ID
            (ReserveMode::Connect, REG_OK),
        ]
    );
    let first = &h.ix500_attempts()[0].0;
    assert_eq!(first.host_id, [2, 0, 0, 0, 0, 1, 0, 0]);
    assert!(
        s.registration_note()
            .unwrap()
            .contains("Connect Application")
    );
    s.close().await.unwrap();
    // a scanner that refuses that too wants the USB set-up
    h.ix500_connect_ok(false);
    assert!(matches!(
        open_with(ep, &Access::none()).await,
        Err(Error::HostNotRegistered)
    ));
}

/// A real iX500 (firmware 0U00) after a factory reset answers unknown host IDs with -6, not -7
/// (issue #6).
#[tokio::test]
async fn a_reset_scanner_refusing_host_ids_with_minus_6_takes_the_connect_application() {
    let (ep, h) = FakeScanner::start_as(FakeModel::Ix500).await;
    h.ix500_announce_setup(false);
    h.ix500_unknown_status(REG_NO_HOST);
    let s = open_with(ep, &Access::none()).await.unwrap();
    let tried: Vec<(ReserveMode, i32)> = h
        .ix500_attempts()
        .iter()
        .map(|(r, st)| (r.mode, *st))
        .collect();
    assert_eq!(
        tried,
        vec![
            (ReserveMode::Pc, REG_NO_HOST),
            (ReserveMode::Pc, REG_NO_HOST),
            (ReserveMode::Connect, REG_OK),
        ]
    );
    s.close().await.unwrap();
    h.ix500_connect_ok(false);
    assert!(matches!(
        open_with(ep, &Access::none()).await,
        Err(Error::HostNotRegistered)
    ));
}

#[tokio::test]
async fn the_host_id_that_worked_is_kept_and_used_first() {
    let dir = temp("kept");
    let access = Access::file(dir.join("ix500.json"));
    let (ep, h) = FakeScanner::start_as(FakeModel::Ix500).await;
    open_with(ep, &access).await.unwrap().close().await.unwrap();
    let k = access.get("TEST000005").unwrap();
    assert_eq!(k.host_id, "0a11223344550000");
    assert_eq!((k.mode.as_str(), k.interface_version), ("pc", 6));
    assert_eq!(access.last().as_deref(), Some("TEST000005"));
    // the scanner stops naming it (e.g. after power on): the kept one is tried first
    h.ix500_announce_setup(false);
    let before = h.ix500_attempts().len();
    let s = open_with(ep, &access).await.unwrap();
    let after = h.ix500_attempts();
    assert_eq!(after.len(), before + 1, "one registration was enough");
    assert_eq!(after[before].0.host_id, SETUP_HOST_ID);
    s.close().await.unwrap();
    // a scanner that does not answer the search: the model seen last and the kept facts
    h.answer_as(&[]);
    let s = Session::open_full(ep, identity(), Some(&IX500), &Trust::none(), &access)
        .await
        .unwrap();
    assert_eq!(s.model(), &IX500);
    assert_eq!(
        h.ix500_registered().unwrap().password.as_deref(),
        Some("0005"),
        "the factory password from the serial kept"
    );
    s.close().await.unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_silent_scanner_is_known_by_its_vens_device_name() {
    let (ep, h) = FakeScanner::start_as(FakeModel::Ix100).await;
    h.answer_as(&[]);
    let mac = [2, 0, 0, 0, 0, 1];
    assert_eq!(model_at(ep, mac, None).await.unwrap(), &IX100);
    // no search reply, nothing kept: no serial, so no factory password; the setup asks
    assert!(matches!(
        open_with(ep, &Access::none()).await,
        Err(Error::Password { entered: false })
    ));
    let pw = Access::none().with_password(Some("0010".into()));
    let s = open_with(ep, &pw).await.unwrap();
    assert_eq!(s.model(), &IX100);
    s.close().await.unwrap();
}

#[tokio::test]
async fn the_scan_button_arrives_as_a_notice() {
    let (ep, h) = FakeScanner::start_as(FakeModel::Ix500).await;
    let mut s = open_with(ep, &Access::none()).await.unwrap();
    assert!(s.listens_for_button());
    assert!(!s.take_button_press());
    h.button_after(Duration::from_millis(50));
    tokio::time::timeout(
        Duration::from_secs(5),
        wait_for_button(&mut s, Duration::from_millis(20)),
    )
    .await
    .unwrap()
    .unwrap();
    // the three copies of one press count once
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!s.take_button_press());
    s.close().await.unwrap();
}

#[tokio::test]
async fn power_off_ends_the_session() {
    let (ep, h) = FakeScanner::start_as(FakeModel::Ix500).await;
    let mut s = open_with(ep, &Access::none()).await.unwrap();
    assert!(s.status().await.is_ok());
    h.ix500_power_off(Duration::from_millis(20));
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(matches!(s.status().await, Err(Error::Protocol(_))));
}

#[tokio::test]
async fn the_page_counters_are_read_on_the_ix500() {
    let (ep, h) = FakeScanner::start_as(FakeModel::Ix500).await;
    h.counters(77, 70, 7);
    let mut s = open_with(ep, &Access::none()).await.unwrap();
    let c = s.read_counters().await.unwrap();
    assert_eq!((c.total, c.counter_b, c.counter_c), (77, 70, 7));
    s.close().await.unwrap();
}

#[tokio::test]
async fn the_ix100_scans_one_side_sheet_after_sheet() {
    let (ep, h) = FakeScanner::start_as(FakeModel::Ix100).await;
    h.pages(2);
    let access = Access::none().with_sheet_wait(Duration::from_millis(300));
    let mut s = open_with(ep, &access).await.unwrap();
    assert_eq!(s.model(), &IX100);
    let r = h.ix500_registered().unwrap();
    assert_eq!(r.password.as_deref(), Some("0010"));
    let skip = h.cdbs().len();
    // the app asks for both sides at 600 dpi: the iX100 gives the front at 300
    let pages = s
        .scan(
            ScanSettings {
                dpi: IX100.nearest_dpi(600),
                ..DUPLEX
            },
            Trigger::Pc,
        )
        .await
        .unwrap();
    assert_eq!(pages.len(), 2);
    assert!(pages.iter().all(|p| p.side == Side::Front));
    assert!(pages[0].jpeg.starts_with(&[0xff, 0xd8, 0xff]));
    assert_eq!(h.out_of_order(), 0);
    // scansnack protocol-ix100.md "Scan sequence", then the wait and the release
    let o = ops(&h, skip);
    assert_eq!(
        &o[..14],
        &[
            0xD5, 0xD8, 0xE9, 0xD4, 0xC2, 0x03, 0xE0, 0x28, 0x03, 0xC2, 0x28, 0xC2, 0xC2, 0xE0
        ]
    );
    assert_eq!(&o[o.len() - 3..], &[0xC2, 0xD8, 0xD6]);
    let cdbs = h.cdbs();
    assert_eq!(
        cdbs[skip + 2][..],
        [0xE9, 0, 0, 0, 0, 0, 0, 0x20, 0, 0],
        "the captured window"
    );
    assert!(
        cdbs[skip..].iter().all(|c| c[0] != 0x28 || c[5] == 0),
        "no back side read"
    );
    s.close().await.unwrap();
}

#[tokio::test]
async fn the_ix100_takes_any_host_id() {
    let (ep, h) = FakeScanner::start_as(FakeModel::Ix100).await;
    h.ix500_announce_setup(false);
    let s = open_with(ep, &Access::none()).await.unwrap();
    let r = h.ix500_registered().unwrap();
    assert_eq!(
        (r.mode, r.host_id),
        (ReserveMode::Pc, [2, 0, 0, 0, 0, 1, 0, 0])
    );
    s.close().await.unwrap();
    let mut s = open_with(ep, &Access::none()).await.unwrap();
    assert!(matches!(
        s.read_counters().await,
        Err(Error::NotSupported { .. })
    ));
    s.close().await.unwrap();
    let _ = SETUP_HOST_IP;
}

#[tokio::test]
async fn one_search_tells_the_two_vens_layouts_apart() {
    // the session's search sends ssNR and VENS once per round; the 144-byte reply is the
    // iX1300's, the 132-byte one the iX500's or iX100's
    for (fake, want) in [
        (FakeModel::Ix1600, &IX1600),
        (FakeModel::Ix1300, &IX1300),
        (FakeModel::Ix500, &IX500),
        (FakeModel::Ix100, &IX100),
    ] {
        let (ep, h) = FakeScanner::start_as(fake).await;
        let m = model_at(ep, [2, 0, 0, 0, 0, 1], None).await.unwrap();
        assert_eq!(m, want, "{fake:?}");
        assert_eq!(
            h.probes_received(),
            [*b"ssNR", *b"VENS"],
            "{fake:?}: one round"
        );
    }
}
