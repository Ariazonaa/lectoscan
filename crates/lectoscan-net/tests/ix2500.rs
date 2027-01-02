//! The iX2500 against the test scanner in its iX2500 mode, which follows the requests and replies
//! snapctl documents (`docs/protocol.md`): discovery, pinning the key on first use, pairing with
//! the approval on the touch panel, PC and button scans, and the errors.

use std::net::{Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::time::Duration;

use lectoscan_net::fake::ix2500::{CERTIFICATES, SERIAL};
use lectoscan_net::fake::{FakeApproval, FakeHandle, FakeModel, FakeReply, FakeScanner};
use lectoscan_net::ix2500::{self, local_id, pin_of};
use lectoscan_net::{
    Endpoint, Error, Identity, NetworkFolder, PanelProfile, ScanSettings, Session, Trigger, Trust,
    find_scanners, panel_prof_id, wait_for_button,
};
use lectoscan_proto::ix2500::{lower_hex, upper_hex};
use lectoscan_proto::model::IX2500;
use lectoscan_proto::scsi::Side;

fn identity() -> Identity {
    Identity {
        host_id: 0x1122334455667788u64.to_be_bytes(),
        host_mac: [2, 0, 0, 0, 0, 1],
        host_port: 55265,
        user_id: "aaaabbbbccccddddeeeeffff00001111".into(),
        prof_id: "99998888777766665555444433332222".into(),
    }
}

fn lid() -> String {
    upper_hex(&local_id(&identity()))
}

/// A trust file of its own per test, in the temporary folder.
fn trust(name: &str) -> (Trust, PathBuf) {
    let dir = std::env::temp_dir().join(format!("lectoscan-ix2500-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    (Trust::file(dir.join("ix2500.json")), dir)
}

async fn fake() -> (Endpoint, FakeHandle) {
    let (ep, h) = FakeScanner::start_as(FakeModel::Ix2500).await;
    h.ix2500_approval(FakeApproval::After(1));
    (ep, h)
}

/// A paired fake and an open session.
async fn paired(name: &str) -> (Endpoint, FakeHandle, Trust, PathBuf, Session) {
    let (ep, h) = fake().await;
    let (t, dir) = trust(name);
    ix2500::pair(ep, &identity(), &t).await.unwrap();
    let s = Session::open_with(ep, identity(), None, &t).await.unwrap();
    (ep, h, t, dir, s)
}

fn settings(duplex: bool, dpi: u16) -> ScanSettings {
    ScanSettings {
        color: true,
        dpi,
        duplex,
        double_feed: true,
    }
}

#[tokio::test]
async fn the_search_finds_the_ix2500_and_it_is_supported() {
    let (ep, h) = fake().await;
    let t = SocketAddr::from((Ipv4Addr::LOCALHOST, ep.discovery_port));
    let found = find_scanners(&[t], Duration::from_millis(500)).await;
    assert_eq!(found.len(), 1, "{found:?}");
    let r = &found[0].reply;
    assert_eq!(r.model.as_deref(), Some("ScanSnap iX2500"));
    assert_eq!(r.known_model(), Some(&IX2500));
    assert!(found[0].supported());
    assert_eq!(r.raw.len(), 164);
    assert_eq!(r.serial().as_deref(), Some(SERIAL));
    assert_eq!(r.occupied(), Some(false));
    h.ix2500_select(Some(&lid()));
    let found = find_scanners(&[t], Duration::from_millis(500)).await;
    assert_eq!(found[0].reply.occupied(), Some(true));
    assert_eq!(found[0].reply.panel_host(), Some(local_id(&identity())));
}

#[tokio::test]
async fn pairing_pins_the_key_on_first_use_and_installs_the_panel_profile() {
    let (ep, h) = fake().await;
    let (t, dir) = trust("first-use");
    let p = ix2500::pair(ep, &identity(), &t).await.unwrap();
    assert!(p.approved_now && p.selected);
    assert_eq!(p.serial, SERIAL);
    let pin = lower_hex(&pin_of(CERTIFICATES[0]).unwrap());
    // the SPKI hash as `openssl pkey -pubin -outform DER | sha256sum` gives it
    assert_eq!(
        pin,
        "f84f34bc007b8963989a9f79f7dd3dfb5b7035414bfce854f39f2e0878c35ad0"
    );
    let known = t.get(SERIAL).unwrap().unwrap();
    assert_eq!(known.spki_sha256, pin);
    assert_eq!(known.key.as_deref(), Some("FAKEKEY1"));
    let profiles = h.ix2500_profiles(&lid()).unwrap();
    assert_eq!(profiles["profiles"][0]["destination"], "Lectoscan");
    assert_eq!(profiles["profiles"][0]["user_id"], lid());
    assert!(
        h.ix2500_connector(&lid())
            .unwrap()
            .starts_with("Lectoscan@")
    );
    // snapctl docs/protocol.md section 7.5: the profile under the settings lock, unlocked after
    let calls = h.ix2500_calls();
    let at = |c: &str| calls.iter().position(|x| x == c).unwrap_or(usize::MAX);
    assert!(at("POST session/auth-info/ create") < at("POST session/ create"));
    assert!(
        at("POST init-function/connector-info/ register") < at("POST init-function/device/ lock")
    );
    assert!(at("POST init-function/device/ lock") < at("POST profiles/"));
    assert!(at("POST profiles/") < at("POST term-function/device/ unlock"));
    assert_eq!(
        calls.last().map(String::as_str),
        Some("POST session/ delete")
    );
    assert_eq!(h.ix2500_lock(), None);
    // pairing again needs no new approval
    let again = ix2500::pair(ep, &identity(), &t).await.unwrap();
    assert!(!again.approved_now);
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn the_same_key_opens_a_session_a_changed_one_is_refused() {
    let (ep, h, t, dir, s) = paired("pin").await;
    assert_eq!(s.model(), &IX2500);
    let d = s.device().unwrap();
    assert_eq!(
        (d.product.as_str(), d.revision.as_str()),
        ("ScanSnap iX2500", "0W00")
    );
    s.close().await.unwrap();
    // the scanner now shows another key: nothing secret goes out
    h.ix2500_certificate(1);
    let creates_before = count(&h, "POST session/ create");
    let e = Session::open_with(ep, identity(), None, &t)
        .await
        .unwrap_err();
    match &e {
        Error::CertificateChanged { pinned, presented } => {
            assert_eq!(*pinned, lower_hex(&pin_of(CERTIFICATES[0]).unwrap()));
            assert_eq!(*presented, lower_hex(&pin_of(CERTIFICATES[1]).unwrap()));
        }
        other => panic!("{other:?}"),
    }
    assert!(matches!(
        ix2500::pair(ep, &identity(), &t).await,
        Err(Error::CertificateChanged { .. })
    ));
    assert_eq!(count(&h, "POST session/ create"), creates_before);
    assert_eq!(count(&h, "POST session/auth-info/ create"), 1);
    // the stored key stays until the user forgets it on purpose
    assert_eq!(
        t.get(SERIAL).unwrap().unwrap().spki_sha256,
        lower_hex(&pin_of(CERTIFICATES[0]).unwrap())
    );
    assert!(t.forget(SERIAL).unwrap());
    let p = ix2500::pair(ep, &identity(), &t).await.unwrap();
    assert!(p.approved_now, "a new approval after forgetting");
    assert_eq!(p.spki_sha256, lower_hex(&pin_of(CERTIFICATES[1]).unwrap()));
    Session::open_with(ep, identity(), None, &t)
        .await
        .unwrap()
        .close()
        .await
        .unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

fn count(h: &FakeHandle, call: &str) -> usize {
    h.ix2500_calls().iter().filter(|c| *c == call).count()
}

#[tokio::test]
async fn an_unpaired_ix2500_says_so() {
    let (ep, _h) = fake().await;
    let (t, dir) = trust("unpaired");
    assert!(matches!(
        Session::open_with(ep, identity(), None, &t).await,
        Err(Error::NotPaired)
    ));
    // without a trust file at all, as the plain open
    assert!(matches!(
        Session::open(ep, identity()).await,
        Err(Error::NotPaired)
    ));
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn approval_denied_expired_busy_or_unanswered() {
    for (answer, want) in [
        (FakeApproval::Deny, "denied"),
        (FakeApproval::Expire, "expired"),
        (FakeApproval::Busy, "busy"),
        (FakeApproval::Never, "expired"),
    ] {
        let (ep, h) = fake().await;
        h.ix2500_approval(answer);
        let (t, dir) = trust(&format!("approval-{want}-{answer:?}"));
        let e = ix2500::pair_within(ep, &identity(), &t, Duration::from_millis(1500))
            .await
            .unwrap_err();
        let got = match e {
            Error::ApprovalDenied => "denied",
            Error::ApprovalExpired => "expired",
            Error::Busy => "busy",
            other => panic!("{answer:?}: {other:?}"),
        };
        assert_eq!(got, want, "{answer:?}");
        if answer == FakeApproval::Never {
            assert_eq!(h.ix2500_cancelled(), 1, "the prompt is withdrawn");
        }
        // the key was pinned, no approval stored
        assert_eq!(t.get(SERIAL).unwrap().unwrap().key, None);
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[tokio::test]
async fn a_key_the_scanner_forgot_is_approved_again_when_pairing() {
    let (ep, h, t, dir, s) = paired("forgotten-key").await;
    s.close().await.unwrap();
    h.ix2500_forget_keys();
    assert!(matches!(
        Session::open_with(ep, identity(), None, &t).await,
        Err(Error::NotPaired)
    ));
    let p = ix2500::pair(ep, &identity(), &t).await.unwrap();
    assert!(p.approved_now);
    assert_eq!(
        t.get(SERIAL).unwrap().unwrap().key.as_deref(),
        Some("FAKEKEY1")
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn pc_scans_simplex_and_duplex() {
    let (_ep, h, _t, dir, mut s) = paired("scan").await;
    h.pages(2);
    let pages = s.scan(settings(false, 300), Trigger::Pc).await.unwrap();
    assert_eq!(pages.len(), 2);
    assert!(pages.iter().all(|p| p.side == Side::Front));
    assert_eq!(pages.iter().map(|p| p.sheet).collect::<Vec<_>>(), [1, 2]);
    assert_eq!((pages[0].width, pages[0].height), (2608, 832));
    // snapctl docs/protocol.md section 9.4: images delete, end, unlock
    let calls = h.ix2500_calls();
    let tail: Vec<&str> = calls.iter().rev().take(3).map(String::as_str).collect();
    assert_eq!(
        tail,
        [
            "POST term-function/device/ unlock",
            "POST scan-control/ end",
            "POST scan-control/images/ delete"
        ]
    );
    assert_eq!(h.ix2500_lock(), None);
    h.pages(2);
    h.tag_pages();
    let pages = s.scan(settings(true, 600), Trigger::Pc).await.unwrap();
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
    let tags: Vec<(u32, bool)> = pages
        .iter()
        .flat_map(|p| lectoscan_net::fake::page_tags(&p.jpeg))
        .collect();
    assert_eq!(tags, [(3, false), (3, true), (4, false), (4, true)]);
    s.close().await.unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn the_task_asks_for_what_the_scan_wants() {
    let (_ep, h, _t, dir, mut s) = paired("task").await;
    h.pages(1);
    let mut task = None;
    s.scan_each(settings(true, 600), Trigger::Pc, |_| {
        task = h.ix2500_task();
    })
    .await
    .unwrap();
    let task = task.unwrap();
    let doc = &task["edge_image_process"]["individual_parameters"]["document"];
    // 600 dpi is more than the iX2500 takes: 400
    assert_eq!(doc["resolution"], 400);
    assert_eq!(doc["paper_handling"], 1);
    assert_eq!(doc["color_mode"], 2, "colour; grey is made on the PC");
    assert_eq!(
        task["streams"]["set_window"]["data"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    s.close().await.unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn an_empty_feeder_and_a_jam() {
    let (_ep, h, _t, dir, mut s) = paired("errors").await;
    h.pages(0);
    assert!(matches!(
        s.scan(settings(false, 300), Trigger::Pc).await,
        Err(Error::FeederEmpty)
    ));
    assert_eq!(h.ix2500_lock(), None, "unlocked after the refused start");
    h.pages(3);
    h.jam_after(2);
    match s.scan(settings(false, 300), Trigger::Pc).await {
        Err(Error::Partial { pages, cause }) => {
            assert_eq!(pages.len(), 1);
            assert!(matches!(*cause, Error::Scanner(sense) if sense.is_paper_jam()));
        }
        other => panic!("{other:?}"),
    }
    // both jobs ended with an error and say so (snapctl docs/protocol.md section 9.4)
    assert_eq!(h.ix2500_notified(), [65535, 65535]);
    assert_eq!(h.ix2500_lock(), None);
    s.close().await.unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn another_computer_selected_on_the_panel() {
    let (ep, h, t, dir, mut s) = paired("selected").await;
    h.ix2500_select(Some("0123456789ABCDEF0123456789ABCDEF"));
    h.pages(1);
    assert!(matches!(
        s.scan(settings(false, 300), Trigger::Pc).await,
        Err(Error::NotSelected)
    ));
    s.close().await.unwrap();
    assert!(matches!(
        Session::open_with(ep, identity(), None, &t).await,
        Err(Error::NotSelected)
    ));
    // this computer selected: scans
    h.ix2500_select(Some(&lid()));
    let mut s = Session::open_with(ep, identity(), None, &t).await.unwrap();
    assert_eq!(
        s.scan(settings(false, 300), Trigger::Pc)
            .await
            .unwrap()
            .len(),
        1
    );
    s.close().await.unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn the_scan_button_is_read_from_the_hardware_status() {
    let (_ep, h, _t, dir, mut s) = paired("button").await;
    // the first reading is only the baseline
    assert!(!s.status().await.unwrap().button_requested());
    h.button_after(Duration::from_millis(300));
    tokio::time::timeout(
        Duration::from_secs(5),
        wait_for_button(&mut s, Duration::from_millis(100)),
    )
    .await
    .unwrap()
    .unwrap();
    // one press counts once
    assert!(!s.status().await.unwrap().button_requested());
    h.pages(1);
    assert_eq!(
        s.scan(settings(false, 300), Trigger::Button)
            .await
            .unwrap()
            .len(),
        1
    );
    s.close().await.unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn a_session_the_scanner_dropped_is_opened_again() {
    let (_ep, h, _t, dir, mut s) = paired("renew").await;
    h.ix2500_drop_sessions();
    let st = s.status().await.unwrap();
    assert!(st.paper_loaded(), "one sheet in the test scanner's feeder");
    h.pages(1);
    assert_eq!(
        s.scan(settings(false, 300), Trigger::Pc)
            .await
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        count(&h, "POST session/ create"),
        3,
        "pairing, open, renewal"
    );
    s.close().await.unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn a_silent_ix2500_is_found_by_its_https_port() {
    let (ep, h, t, dir, s) = paired("silent").await;
    s.close().await.unwrap();
    h.answer_as(&[]);
    let s = Session::open_with(ep, identity(), None, &t).await.unwrap();
    assert_eq!(s.model(), &IX2500);
    s.close().await.unwrap();
    // with the model seen last no guess is needed
    let s = Session::open_with(ep, identity(), Some(&IX2500), &t)
        .await
        .unwrap();
    s.close().await.unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn the_counters_are_not_supported_yet() {
    let (_ep, _h, _t, dir, mut s) = paired("counters").await;
    assert!(matches!(
        s.read_counters().await,
        Err(Error::NotSupported {
            what: "page counters",
            ..
        })
    ));
    s.close().await.unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn an_ix1600_fake_still_answers_as_before() {
    let (ep, h) = FakeScanner::start().await;
    h.answer_as(&[FakeReply::Ix1600]);
    let s = Session::open(ep, identity()).await.unwrap();
    assert_eq!(s.model().name, "ScanSnap iX1600");
    s.close().await.unwrap();
}

fn nas(name: &str) -> PanelProfile {
    PanelProfile {
        folder: Some(NetworkFolder {
            server: "192.0.2.10".into(),
            path: "/scans".into(),
            user: "scanner".into(),
            password: "secret".into(),
            drop_blank: true,
            turn: false,
        }),
        ..PanelProfile::new(
            &panel_prof_id(&identity().prof_id, name),
            name,
            300,
            true,
            true,
        )
    }
}

fn uploaded(h: &FakeHandle) -> Vec<serde_json::Value> {
    h.ix2500_profiles(&lid()).unwrap()["profiles"]
        .as_array()
        .cloned()
        .unwrap_or_default()
}

#[tokio::test]
async fn pairing_with_folders_puts_them_next_to_the_panel_profile() {
    let (ep, h) = fake().await;
    let (t, dir) = trust("pair-folders");
    ix2500::pair_with_folders(ep, &identity(), &t, &[nas("NAS")])
        .await
        .unwrap();
    let p = uploaded(&h);
    assert_eq!(p.len(), 2, "{p:?}");
    assert_eq!(p[0]["prof_type"], 0);
    assert_eq!(p[0]["destination"], "Lectoscan");
    assert_eq!(p[1]["prof_type"], 3);
    assert_eq!(p[1]["prof_name"], "NAS");
    assert_eq!(p[1]["user_id"], lid());
    assert_eq!(p[1]["network_folder_info"]["host_id"], "1122334455667788");
    // pairing without folders leaves this computer's profile alone again
    ix2500::pair(ep, &identity(), &t).await.unwrap();
    assert_eq!(uploaded(&h).len(), 1);
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn folders_are_written_and_taken_away_again_without_the_panel() {
    let (ep, h) = fake().await;
    let (t, dir) = trust("write-folders");
    // not paired yet: nothing is sent past the search, no prompt on the panel
    assert!(matches!(
        ix2500::write_folders(ep, &identity(), &t, &[nas("NAS")]).await,
        Err(Error::NotPaired)
    ));
    assert_eq!(count(&h, "POST session/auth-info/ create"), 0);
    assert!(h.ix2500_profiles(&lid()).is_none());

    ix2500::pair(ep, &identity(), &t).await.unwrap();
    let approvals = count(&h, "POST session/auth-info/ create");
    ix2500::write_folders(ep, &identity(), &t, &[nas("NAS"), nas("Archiv")])
        .await
        .unwrap();
    let p = uploaded(&h);
    assert_eq!(p.len(), 3);
    assert_eq!(p[0]["prof_type"], 0, "this computer's profile stays first");
    assert_eq!(
        (&p[1]["prof_name"], &p[2]["prof_name"]),
        (&"NAS".into(), &"Archiv".into())
    );
    // a profile without a folder is no folder: left out
    let plain = PanelProfile::new(
        &panel_prof_id(&identity().prof_id, "pc"),
        "PC",
        300,
        true,
        true,
    );
    ix2500::write_folders(ep, &identity(), &t, &[plain, nas("NAS")])
        .await
        .unwrap();
    assert_eq!(uploaded(&h).len(), 2);
    ix2500::write_folders(ep, &identity(), &t, &[])
        .await
        .unwrap();
    assert_eq!(uploaded(&h).len(), 1);
    assert_eq!(count(&h, "POST session/auth-info/ create"), approvals);
    assert_eq!(h.ix2500_lock(), None);
    assert_eq!(
        h.ix2500_calls().last().map(String::as_str),
        Some("POST session/ delete")
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn folders_that_would_not_fit_are_not_sent() {
    let (ep, h) = fake().await;
    let (t, dir) = trust("full");
    ix2500::pair(ep, &identity(), &t).await.unwrap();
    // 99 of other computers and this computer's one: the scanner is full
    h.ix2500_other_profiles(99);
    let e = ix2500::write_folders(ep, &identity(), &t, &[nas("NAS")])
        .await
        .unwrap_err();
    assert!(e.to_string().contains("at most 100"), "{e}");
    assert_eq!(uploaded(&h).len(), 1);
    assert_eq!(h.ix2500_lock(), None);
    // replacing a folder by another fits
    h.ix2500_other_profiles(98);
    ix2500::write_folders(ep, &identity(), &t, &[nas("NAS")])
        .await
        .unwrap();
    ix2500::write_folders(ep, &identity(), &t, &[nas("Archiv")])
        .await
        .unwrap();
    assert_eq!(uploaded(&h)[1]["prof_name"], "Archiv");
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn folders_the_scanner_has_already_are_not_written_again() {
    let (ep, h) = fake().await;
    let (t, dir) = trust("compare");
    ix2500::pair(ep, &identity(), &t).await.unwrap();
    let applies = |h: &FakeHandle| count(h, "POST profiles/");
    // nothing to change after pairing: read, not written
    assert!(
        !ix2500::write_folders(ep, &identity(), &t, &[])
            .await
            .unwrap()
    );
    let before = applies(&h);
    assert!(
        ix2500::write_folders(ep, &identity(), &t, &[nas("NAS")])
            .await
            .unwrap()
    );
    assert_eq!(applies(&h), before + 1);
    assert!(
        !ix2500::write_folders(ep, &identity(), &t, &[nas("NAS")])
            .await
            .unwrap()
    );
    assert_eq!(applies(&h), before + 1, "the same set is not sent again");
    // another password is another profile: written
    let mut other = nas("NAS");
    other.folder.as_mut().unwrap().password = "new".into();
    assert!(
        ix2500::write_folders(ep, &identity(), &t, &[other])
            .await
            .unwrap()
    );
    // folders this computer wrote before go when none are wanted
    assert!(
        ix2500::write_folders(ep, &identity(), &t, &[])
            .await
            .unwrap()
    );
    assert_eq!(uploaded(&h).len(), 1);
    assert_eq!(h.ix2500_lock(), None);
    let _ = std::fs::remove_dir_all(dir);
}
