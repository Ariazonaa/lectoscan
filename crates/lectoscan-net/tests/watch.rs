use std::time::Duration;

use lectoscan_net::fake::FakeScanner;
use lectoscan_net::{DEFAULT_POLL, Error, Identity, Session, Trigger, wait_for_button};
use lectoscan_proto::ScanMode;

fn identity() -> Identity {
    Identity {
        host_id: 0x1122334455667788u64.to_be_bytes(),
        host_mac: [2, 0, 0, 0, 0, 1],
        host_port: 55265,
        user_id: "u1".into(),
        prof_id: "p1".into(),
    }
}

#[tokio::test(start_paused = true)]
async fn returns_when_byte_14_request_appears() {
    let (ep, h) = FakeScanner::start().await;
    let mut s = Session::open(ep, identity()).await.unwrap();
    h.button_after(Duration::from_secs(1));
    tokio::time::timeout(
        Duration::from_secs(10),
        wait_for_button(&mut s, DEFAULT_POLL),
    )
    .await
    .expect("button not detected")
    .unwrap();
}

#[tokio::test(start_paused = true)]
async fn returns_on_pulse_alone() {
    let (ep, h) = FakeScanner::start().await;
    let mut s = Session::open(ep, identity()).await.unwrap();
    h.button_pulse_only_after(Duration::from_secs(1));
    tokio::time::timeout(
        Duration::from_secs(10),
        wait_for_button(&mut s, DEFAULT_POLL),
    )
    .await
    .expect("pulse not detected")
    .unwrap();
}

#[tokio::test(start_paused = true)]
async fn keeps_waiting_without_button() {
    let (ep, _h) = FakeScanner::start().await;
    let mut s = Session::open(ep, identity()).await.unwrap();
    let r = tokio::time::timeout(
        Duration::from_secs(3),
        wait_for_button(&mut s, DEFAULT_POLL),
    )
    .await;
    assert!(r.is_err(), "returned without a button press");
}

#[tokio::test(start_paused = true)]
async fn button_then_scan_without_trigger_commands() {
    let (ep, h) = FakeScanner::start().await;
    let mut s = Session::open(ep, identity()).await.unwrap();
    let before = h.control_cmds().len();
    h.button_after(Duration::from_secs(1));
    tokio::time::timeout(
        Duration::from_secs(10),
        wait_for_button(&mut s, DEFAULT_POLL),
    )
    .await
    .expect("button not detected")
    .unwrap();
    let pages = s
        .scan(ScanMode::Color300Duplex, Trigger::Button)
        .await
        .unwrap();
    assert_eq!(pages.len(), 2);
    let after: Vec<_> = h.control_cmds().into_iter().skip(before).collect();
    assert!(!after.contains(&(0x41, Some(0x0610))), "{after:?}");
}

#[tokio::test(start_paused = true)]
async fn scan_after_dropped_wait_repairs_channel() {
    let (ep, h) = FakeScanner::start().await;
    let mut s = Session::open(ep, identity()).await.unwrap();
    h.stall_on(0xC2);
    let r = tokio::time::timeout(
        Duration::from_millis(400),
        wait_for_button(&mut s, DEFAULT_POLL),
    )
    .await;
    assert!(r.is_err(), "wait should hang on C2");
    h.clear_stall();
    let pages = s
        .scan(ScanMode::Color300Duplex, Trigger::Button)
        .await
        .unwrap();
    assert_eq!(pages.len(), 2);
}

#[tokio::test(start_paused = true)]
async fn status_timeout_while_waiting_is_returned() {
    let (ep, h) = FakeScanner::start().await;
    let mut s = Session::open(ep, identity()).await.unwrap();
    h.stall_on(0xC2);
    let e = wait_for_button(&mut s, DEFAULT_POLL).await.unwrap_err();
    assert!(matches!(e, Error::Timeout(_)), "{e:?}");
}
