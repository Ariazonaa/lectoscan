//! The iX1500 against the fake scanner in its iX1500 mode, which follows the bytes documented by
//! scansnack (`docs/protocol-ix1500.md`): discovery, session, PC scan, button scan, pairing.

use std::net::{Ipv4Addr, SocketAddr};
use std::time::Duration;

use lectoscan_net::fake::{FakeHandle, FakeModel, FakeScanner};
use lectoscan_net::{
    Endpoint, Error, Identity, ScanSettings, Session, Trigger, find_scanners, pair,
    selected_profile, wait_for_button,
};
use lectoscan_proto::model::{IX1500, IX1600};
use lectoscan_proto::scsi::{Side, cdb};
use serde_json::json;

/// Port 0: the button listener takes a free port and announces that one, so tests can run side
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

async fn open() -> (Endpoint, FakeHandle, Session) {
    let (ep, h) = FakeScanner::start_as(FakeModel::Ix1500).await;
    let s = Session::open(ep, identity()).await.unwrap();
    (ep, h, s)
}

fn ops(h: &FakeHandle, skip: usize) -> Vec<u8> {
    h.cdbs().iter().skip(skip).map(|c| c[0]).collect()
}

#[tokio::test]
async fn discovery_names_the_ix1500_and_it_is_supported() {
    let (ep, _h) = FakeScanner::start_as(FakeModel::Ix1500).await;
    let t = SocketAddr::from((Ipv4Addr::LOCALHOST, ep.discovery_port));
    let found = find_scanners(&[t], Duration::from_millis(500)).await;
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].reply.model.as_deref(), Some("ScanSnap iX1500"));
    assert_eq!(found[0].reply.known_model(), Some(&IX1500));
    assert!(found[0].supported());
}

#[tokio::test]
async fn the_session_opens_like_scansnap_home_with_an_ix1500() {
    let (_ep, h, s) = open().await;
    assert_eq!(s.model(), &IX1500);
    assert_eq!(s.device().unwrap().product, "ScanSnap iX1500");
    // docs/protocol-ix1500.md "App start / connect": 0x13, 0x0100, 0x0210, 0x11 flag 0
    assert_eq!(
        h.control_cmds(),
        vec![
            (0x13, None),
            (0x41, Some(0x0100)),
            (0x41, Some(0x0210)),
            (0x11, None)
        ]
    );
    // channel A: INQUIRY, VPD (0x90), E7, C2; channel B: C2
    assert_eq!(
        h.cdbs(),
        vec![
            cdb::inquiry(),
            cdb::vpd_f0_len(0x90),
            cdb::e7(),
            cdb::status(0x30),
            cdb::status(0x30)
        ]
    );
    assert_eq!(h.max_scan_connections(), 1, "channel A closed before B");
    // the button listener's port is the one registered
    assert!(s.listens_for_button());
    let host = h.registered_host().unwrap();
    assert_ne!(host.port(), 0);
}

#[tokio::test]
async fn a_silent_scanner_is_told_by_its_device_name() {
    let (ep, h) = FakeScanner::start_as(FakeModel::Ix1500).await;
    h.answer_as(&[]); // silent after a session, as the real ones are for a while
    let s = Session::open(ep, identity()).await.unwrap();
    assert_eq!(s.model(), &IX1500);
    assert_eq!(h.control_cmds()[..2], [(0x13, None), (0x13, None)]);
    // with the model seen last no extra 0x13 is needed
    let (ep, h) = FakeScanner::start_as(FakeModel::Ix1500).await;
    h.answer_as(&[]);
    let s = Session::open_as(ep, identity(), Some(&IX1500))
        .await
        .unwrap();
    assert_eq!(s.model(), &IX1500);
    assert_eq!(h.control_cmds()[0], (0x13, None));
    assert_eq!(h.control_cmds()[1], (0x41, Some(0x0100)));
}

#[tokio::test]
async fn an_ix1600_stays_an_ix1600() {
    let (ep, h) = FakeScanner::start().await;
    h.answer_as(&[]);
    // silent and no hint: its 0x13 reply names no known model, so it is taken as an iX1600
    let s = Session::open(ep, identity()).await.unwrap();
    assert_eq!(s.model(), &IX1600);
    assert!(!s.listens_for_button());
}

#[tokio::test]
async fn pc_scan_follows_scansnacks_sequence() {
    let (_ep, h, mut s) = open().await;
    h.pages(2);
    let before = h.cdbs().len();
    let calls = h.control_cmds().len();
    let pages = s.scan(ScanSettings::DEFAULT, Trigger::Pc).await.unwrap();
    let got: Vec<(Side, u32, u32, u32)> = pages
        .iter()
        .map(|p| (p.side, p.sheet, p.width, p.height))
        .collect();
    assert_eq!(
        got,
        vec![
            (Side::Front, 1, 2608, 832),
            (Side::Back, 1, 2608, 832),
            (Side::Front, 2, 2608, 832),
            (Side::Back, 2, 2608, 832)
        ]
    );
    // 0x0100 right before 0x0610 (device.py Device._scan)
    assert_eq!(
        h.control_cmds()[calls..],
        [(0x41, Some(0x0100)), (0x41, Some(0x0610))]
    );
    // D5, D8, E9, D4, 03, then per sheet E0, READs, 03 at each side's end, one image info
    let cdbs = h.cdbs()[before..].to_vec();
    let ops: Vec<u8> = cdbs.iter().map(|c| c[0]).collect();
    assert_eq!(ops[..6], [0xD5, 0xD8, 0xE9, 0xD4, 0x03, 0xE0]);
    assert!(!ops.contains(&0xF1), "no F1 on the iX1500");
    assert_eq!(ops.iter().filter(|&&o| o == 0xD5).count(), 1, "one D5");
    assert_eq!(*ops.last().unwrap(), 0xD6);
    let frames = h.frames();
    let window = &frames
        .iter()
        .find(|(scan, f)| *scan && f[48] == 0xE9)
        .unwrap()
        .1;
    assert_eq!(
        &window[64..96],
        &ScanSettings::DEFAULT.window_block_for(&IX1500)[..]
    );
    assert_eq!(
        &window[72..76],
        &[0x00, 0x00, 0x44, 0xdc],
        "iX1500 scan height"
    );
    let infos: Vec<&Vec<u8>> = cdbs
        .iter()
        .filter(|c| c[0] == 0x28 && c[2] == 0x80)
        .collect();
    assert_eq!(infos.len(), 2, "one image info per sheet");
    let reads: Vec<&Vec<u8>> = cdbs.iter().filter(|c| c[0] == 0x28 && c[2] == 0).collect();
    assert!(
        reads.iter().all(|c| c[6..9] == [0x02, 0, 0]),
        "READ length 0x20000"
    );
    assert_eq!(h.out_of_order(), 0);
}

#[tokio::test]
async fn button_press_by_udp_starts_a_scan_with_the_profile_selected() {
    let (_ep, h, mut s) = open().await;
    assert!(!s.take_button_press());
    h.button_after(Duration::from_millis(20));
    tokio::time::timeout(
        Duration::from_secs(3),
        wait_for_button(&mut s, Duration::from_millis(20)),
    )
    .await
    .expect("the press arrives")
    .unwrap();
    // the C2 status says nothing in this mode: the notice alone told it
    assert!(!s.status().await.unwrap().button_requested());
    let calls = h.control_cmds().len();
    let pages = s
        .scan(ScanSettings::DEFAULT, Trigger::Button)
        .await
        .unwrap();
    assert_eq!(pages.len(), 2);
    // the iX1500 wants 0x0610 for a button scan too (3/80/33 otherwise)
    assert_eq!(
        h.control_cmds()[calls..],
        [(0x41, Some(0x0100)), (0x41, Some(0x0610))]
    );
    // the repeats of the same press count once
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(!s.take_button_press(), "repeats of one press are one press");
    h.button_after(Duration::ZERO);
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(s.take_button_press(), "a new press counts");
}

#[tokio::test]
async fn gray_is_asked_for_in_the_mode_block() {
    let (_ep, h, mut s) = open().await;
    let gray = ScanSettings {
        color: false,
        dpi: 150,
        duplex: false,
        double_feed: true,
    };
    let pages = s.scan(gray, Trigger::Pc).await.unwrap();
    assert_eq!(pages.len(), 1, "simplex keeps the front");
    let frames = h.frames();
    let mode = &frames
        .iter()
        .find(|(scan, f)| *scan && f[48] == 0xD4)
        .unwrap()
        .1;
    assert_eq!(&mode[64..144], &gray.mode_block_for(&IX1500)[..]);
    assert_eq!((mode[64 + 13], mode[64 + 40]), (0x00, 0x05));
}

#[tokio::test]
async fn counters_are_not_asked_for() {
    let (_ep, h, mut s) = open().await;
    assert!(matches!(s.read_counters().await, Err(Error::Protocol(_))));
    assert!(!ops(&h, 0).contains(&0xD9));
}

#[tokio::test]
async fn pairing_follows_scansnacks_sequence_with_exact_lengths() {
    let (ep, h) = FakeScanner::start_as(FakeModel::Ix1500).await;
    h.initial_list(
        json!({"conn_user":{"select":{"id":"aaaaaaaaaaaaaaaa","kind":1},
        "users":[{"app_ver":1,"host_id":"aaaaaaaaaaaaaaaa","name":"PC-A"}]},
        "profiles":[],"version":3}),
    );
    let r = pair(ep, &identity(), |_| Ok(())).await.unwrap();
    assert_eq!(r.users, 2);
    assert!(r.read_back);
    assert!(!r.profile_written, "another user is selected");
    assert_eq!(
        h.control_cmds(),
        vec![
            (0x13, None),
            (0x41, Some(0x0100)),
            (0x30, None),
            (0x12, None),
            (0x11, None),
            (0x41, Some(0x0210)),
            (0x41, Some(0x0100)),
            (0x41, Some(0x0110)),
            (0x41, Some(0x0210)),
            (0x30, None),
            (0x12, None),
            (0x11, None),
            (0x41, Some(0x0100)),
        ]
    );
    assert!(!h.pairing(), "pairing state finished");
    let users = h.list()["conn_user"]["users"].clone();
    assert_eq!(users[1]["name"], "Lectoscan");
    assert_eq!(users[1]["host_id"], "1122334455667788");
}

#[tokio::test]
async fn the_panel_choice_is_not_asked_on_the_ix1500() {
    let (ep, h) = FakeScanner::start_as(FakeModel::Ix1500).await;
    assert_eq!(selected_profile(ep, &identity()).await.unwrap(), None);
    assert_eq!(h.control_cmds(), vec![(0x13, None)]);
}

#[tokio::test]
async fn a_scan_without_the_profile_selected_is_refused_by_the_fake() {
    // the fake's 3/80/33 is what makes the 0x0610 before button scans necessary
    let (ep, h) = FakeScanner::start_as(FakeModel::Ix1500).await;
    let mut ch = lectoscan_net::ScanChannel::connect(&ep, [2, 0, 0, 0, 0, 1], Ipv4Addr::LOCALHOST)
        .await
        .unwrap();
    let r = ch
        .cmd(&cdb::open_session(true), 8, &[0; 8], Duration::from_secs(2))
        .await
        .unwrap();
    assert_eq!(r.status, 2);
    let sense = ch
        .cmd(&cdb::request_sense(), 18, &[], Duration::from_secs(2))
        .await
        .unwrap();
    assert_eq!(
        (sense.data[2] & 0x0f, sense.data[12], sense.data[13]),
        (3, 0x80, 0x33)
    );
    drop(h);
}

#[tokio::test]
async fn a_double_feed_keeps_the_sheets_before_it_on_the_ix1500_too() {
    let (_ep, h, mut s) = open().await;
    h.pages(4);
    h.double_feed_after(2);
    let e = s
        .scan(ScanSettings::DEFAULT, Trigger::Pc)
        .await
        .unwrap_err();
    match e {
        Error::Partial { pages, cause } => {
            assert_eq!(
                pages.iter().map(|p| p.sheet).collect::<Vec<_>>(),
                vec![1, 1]
            );
            assert!(
                matches!(*cause, Error::Scanner(ref sn) if sn.is_double_feed()),
                "{cause:?}"
            );
        }
        other => panic!("expected Partial, got {other:?}"),
    }
    assert_eq!(h.cdbs().last(), Some(&cdb::release()));
    // D4 as scansnack's template builds it: detection on (byte 4 0xD0)
    assert_eq!(h.mode_block().unwrap()[4], 0xD0);
}

#[tokio::test]
async fn the_double_feed_switch_leaves_the_ix1500_mode_block_as_it_is() {
    let (_ep, h, mut s) = open().await;
    h.pages(1);
    let off = ScanSettings {
        double_feed: false,
        ..ScanSettings::DEFAULT
    };
    s.scan(off, Trigger::Pc).await.unwrap();
    assert_eq!(
        h.mode_block().unwrap(),
        ScanSettings::DEFAULT.mode_block_for(&IX1500).to_vec()
    );
}

#[tokio::test]
async fn a_double_feed_is_told_by_the_status_and_stops_the_scan() {
    let (_ep, h, mut s) = open().await;
    h.pages(3);
    h.overlap_after(2);
    let e = s
        .scan(ScanSettings::DEFAULT, Trigger::Pc)
        .await
        .unwrap_err();
    let Error::Partial { pages, cause } = e else {
        panic!("expected Partial, got {e:?}");
    };
    assert_eq!(pages.len(), 4, "the sheet that was read stays");
    assert!(matches!(*cause, Error::Overlap { code: 0x55 }), "{cause:?}");
    assert_eq!(h.sheets_fed(), 2, "the third sheet waits in the feeder");
    // the next scan is not stopped by the flag
    assert_eq!(
        s.scan(ScanSettings::DEFAULT, Trigger::Pc)
            .await
            .unwrap()
            .len(),
        2
    );
}

/// The list an iX1500 gives after ScanSnap Home wrote it: profiles, but no computers.
fn without_computers() -> serde_json::Value {
    json!({"profiles": [
        {"prof_id": "a1", "prof_name": "ScanSnap Home", "user_id": "ssh", "disp_order": 1,
         "scan_info": [{"color_mode": "auto"}]},
        {"prof_id": "a2", "prof_name": "Folder", "user_id": "ssh", "disp_order": 2,
         "scan_info": [{"color_mode": "gray"}]}
    ], "version": 1})
}

#[tokio::test]
async fn an_ix1500_that_names_no_computers_is_paired_and_keeps_its_profiles() {
    let (ep, h) = FakeScanner::start_as(FakeModel::Ix1500).await;
    h.initial_list(without_computers());
    let mut backup = String::new();
    let r = pair(ep, &identity(), |b| {
        backup = b.to_owned();
        Ok(())
    })
    .await
    .unwrap();
    assert_eq!((r.users, r.profiles, r.profile_written), (1, 3, true));
    assert!(backup.contains("ScanSnap Home") && !backup.contains("conn_user"));
    assert!(!h.pairing(), "the panel does not stay on \"Processing\"");
    let list = h.list();
    assert_eq!(list["version"], 1);
    assert_eq!(list["conn_user"]["users"][0]["name"], "Lectoscan");
    // from then on it is a list like any other
    let again = pair(ep, &identity(), |_| Ok(())).await.unwrap();
    assert_eq!((again.users, again.profiles), (1, 3));
}

#[tokio::test]
async fn only_pairing_and_only_an_ix1500_makes_the_first_list() {
    let profile = lectoscan_net::PanelProfile::new(&identity().prof_id, "P", 300, true, true);
    let (ep, h) = FakeScanner::start_as(FakeModel::Ix1500).await;
    h.initial_list(without_computers());
    let e = lectoscan_net::write_profiles(ep, &identity(), &[profile], |_| Ok(())).await;
    assert!(e.is_err(), "writing the panel's profiles is not pairing");
    assert!(!h.control_cmds().contains(&(0x41, Some(0x0110))));

    let (ep, h) = FakeScanner::start().await;
    h.initial_list(without_computers());
    let e = pair(ep, &identity(), |_| Ok(())).await;
    assert!(e.is_err(), "never seen on an iX1600: nothing is written");
    assert!(!h.control_cmds().contains(&(0x41, Some(0x0110))));
}

/// After a reset the scanner names no computer, and its panel offers none without a profile: ours
/// comes along at once, also when our user stands there already from an older version (#19).
#[tokio::test]
async fn a_reset_ix1500_gets_the_profile_with_the_user() {
    let (ep, h) = FakeScanner::start_as(FakeModel::Ix1500).await;
    let nobody = json!({"id": "0000000000000000", "kind": 0});
    h.initial_list(
        json!({"conn_user": {"select": nobody, "users": []}, "profiles": [],
        "version": 3}),
    );
    for try_ in 1..=2 {
        let r = pair(ep, &identity(), |_| Ok(())).await.unwrap();
        // written, but it still has to be chosen on the panel
        assert_eq!((r.users, r.profiles, r.profile_written), (1, 1, false));
        let list = h.list();
        assert_eq!(
            list["conn_user"]["select"], nobody,
            "only the panel selects"
        );
        assert_eq!(list["profiles"][0]["prof_id"], identity().prof_id);
        assert!(!h.pairing());
        if try_ == 1 {
            h.set_profiles(json!([])); // as an older version left it
        }
    }

    // not on an iX1600: nobody has seen what it does then
    let (ep, h) = FakeScanner::start().await;
    h.initial_list(
        json!({"conn_user": {"select": nobody, "users": []}, "profiles": [],
        "version": 3}),
    );
    let r = pair(ep, &identity(), |_| Ok(())).await.unwrap();
    assert_eq!((r.users, r.profiles), (1, 0));
}
