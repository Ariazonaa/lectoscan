use std::net::Ipv4Addr;
use std::time::Duration;

use lectoscan_net::fake::FakeScanner;
use lectoscan_net::{Error, ScanChannel, control};
use lectoscan_proto::Status;
use lectoscan_proto::control::{CMD_HELLO, CMD_JSON, CMD_NAME, CMD_REGISTER, CMD_STATE};
use lectoscan_proto::frame::client_frame;
use lectoscan_proto::scsi::{Side, cdb, parse_sense};
use tokio::io::AsyncWriteExt;
use tokio::net::TcpListener;

const MAC: [u8; 6] = [2, 0, 0, 0, 0, 1];
const LOCAL: Ipv4Addr = Ipv4Addr::LOCALHOST;
const T: Duration = Duration::from_secs(5);

fn ctl(cmd: u32, body: &[u8]) -> Vec<u8> {
    client_frame(cmd, body, MAC, [0; 4])
}

async fn chan(ep: &lectoscan_net::Endpoint) -> ScanChannel {
    ScanChannel::connect(ep, MAC, LOCAL).await.unwrap()
}

#[tokio::test]
async fn control_gets_reply() {
    let (ep, h) = FakeScanner::start().await;
    let r = control(&ep, &ctl(CMD_NAME, &[]), T).await.unwrap().unwrap();
    assert_eq!(r.len(), 112);
    let r = control(&ep, &ctl(CMD_STATE, &[]), T)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(r.len(), 32);
    let r = control(&ep, &ctl(CMD_REGISTER, &[0; 352]), T)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(r.len(), 20);
    assert_eq!(r[12..16], [1, 0, 0, 0]);
    assert_eq!(h.control_cmds().len(), 3);
}

#[tokio::test]
async fn json_call_reply_and_log() {
    let (ep, h) = FakeScanner::start().await;
    let body = lectoscan_proto::control::json_call(0x0410, Some("{}"));
    let r = control(&ep, &ctl(CMD_JSON, &body), T)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(r.len(), 36);
    assert_eq!(r[20..22], [0x04, 0x10]);
    assert_eq!(h.control_cmds(), vec![(CMD_JSON, Some(0x0410))]);
}

#[tokio::test]
async fn rejected_registration() {
    let (ep, h) = FakeScanner::start().await;
    h.reject_registration();
    let r = control(&ep, &ctl(CMD_REGISTER, &[0; 352]), T)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(r[12..16], [0, 0, 0, 0]);
}

#[tokio::test]
async fn reply_in_one_byte_pieces() {
    let (ep, h) = FakeScanner::start().await;
    h.drip_replies();
    let r = control(&ep, &ctl(CMD_NAME, &[]), T).await.unwrap().unwrap();
    assert_eq!(r.len(), 112);
    let mut c = chan(&ep).await;
    let r = c.cmd(&cdb::status(0x30), 0x30, &[], T).await.unwrap();
    assert_eq!(r.data.len(), 0x30);
}

#[tokio::test]
async fn hello_gets_no_reply() {
    let (ep, _h) = FakeScanner::start().await;
    let r = control(
        &ep,
        &client_frame(CMD_HELLO, &[], MAC, [0, 0, 0, 1]),
        Duration::from_millis(300),
    )
    .await
    .unwrap();
    assert_eq!(r, None);
}

#[tokio::test]
async fn nobody_listening_is_unreachable() {
    let (mut ep, h) = FakeScanner::start().await;
    drop(h);
    // a port that was just free: bind, remember, release
    ep.control_port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let e = control(&ep, &ctl(CMD_NAME, &[]), T).await.unwrap_err();
    assert!(matches!(e, Error::Unreachable(_)), "{e:?}");
}

#[tokio::test]
async fn silent_scanner_times_out_and_poisons() {
    let (ep, h) = FakeScanner::start().await;
    h.stall_on(0xC2);
    // connected in real time: with the clock paused, a connect the system completes a moment
    // later (macOS) would let the clock jump to its timeout
    let mut c = chan(&ep).await;
    tokio::time::pause();
    let t0 = tokio::time::Instant::now();
    let e = c.cmd(&cdb::status(0x30), 0x30, &[], T).await.unwrap_err();
    assert!(matches!(e, Error::Timeout(_)), "{e:?}");
    assert!(
        t0.elapsed() <= Duration::from_millis(5500),
        "{:?}",
        t0.elapsed()
    );
    assert!(c.is_poisoned());
    let e = c.cmd(&cdb::inquiry(), 0x60, &[], T).await.unwrap_err();
    assert!(
        matches!(&e, Error::Protocol(m) if m.contains("unusable")),
        "{e:?}"
    );
    // the second command never reached the wire
    assert_eq!(h.cdbs(), vec![cdb::status(0x30)]);
}

#[tokio::test]
async fn short_scan_reply_is_protocol_error() {
    let l = TcpListener::bind((LOCAL, 0)).await.unwrap();
    let port = l.local_addr().unwrap().port();
    let mut greeting = vec![0, 0, 0, 16];
    greeting.extend_from_slice(b"ssNR");
    greeting.extend_from_slice(&[0; 8]);
    tokio::spawn(async move {
        let (mut s, _) = l.accept().await.unwrap();
        s.write_all(&greeting).await.unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
        s.write_all(&greeting).await.unwrap(); // 16-byte "reply": status 0, but too short
        tokio::time::sleep(Duration::from_secs(1)).await;
    });
    let ep = lectoscan_net::Endpoint {
        ip: LOCAL,
        control_port: 0,
        scan_port: port,
        discovery_port: 0,
        https_port: 0,
    };
    let mut c = chan(&ep).await;
    let e = c.cmd(&cdb::feed(), 0, &[], T).await.unwrap_err();
    assert!(matches!(e, Error::Protocol(_)), "{e:?}");
}

#[tokio::test]
async fn scan_model_feeds_and_reads() {
    let (ep, h) = FakeScanner::start().await;
    h.pages(1);
    let mut c = chan(&ep).await;
    let st = Status(c.cmd(&cdb::status(0x30), 0x30, &[], T).await.unwrap().data);
    assert!(st.paper_loaded());
    assert!(!st.button_requested());

    let r = c.cmd(&cdb::open_session(true), 8, &[], T).await.unwrap();
    assert_eq!((r.status, r.data.len()), (0, 8));
    let r = c.cmd(&cdb::feed(), 0, &[], T).await.unwrap();
    assert_eq!(r.status, 0);
    let info = c
        .cmd(&cdb::image_info(Side::Front), 32, &[], T)
        .await
        .unwrap();
    assert_eq!(info.data[8..12], 2608u32.to_be_bytes());
    assert_eq!(info.data[12..16], 832u32.to_be_bytes());
    let r = c
        .cmd(&cdb::read(Side::Back, 0), 0x30_0000, &[], T)
        .await
        .unwrap();
    assert_eq!(r.status, 2);
    assert_eq!(r.data[..2], [1, 0]);
    assert_eq!(r.data[2..6], [0xff, 0xd8, 0xff, 0xe0]);
    assert_eq!(r.data[r.data.len() - 2..], [0xff, 0xd9]);
    let s = c.cmd(&cdb::request_sense(), 18, &[], T).await.unwrap();
    assert!(parse_sense(&s.data).unwrap().eom);

    // no pages left
    let st = Status(c.cmd(&cdb::status(0x20), 0x20, &[], T).await.unwrap().data);
    assert!(!st.paper_loaded());
    let r = c.cmd(&cdb::feed(), 0, &[], T).await.unwrap();
    assert_eq!(r.status, 2);
    let s = c.cmd(&cdb::request_sense(), 18, &[], T).await.unwrap();
    assert!(parse_sense(&s.data).unwrap().is_feeder_empty());
    c.cmd(&cdb::release(), 0, &[], T).await.unwrap();
    assert_eq!(h.cdbs().first().unwrap(), &cdb::status(0x30));
    assert_eq!(h.cdbs().last().unwrap(), &cdb::release());
}

#[tokio::test]
async fn button_press_and_clear() {
    let (ep, h) = FakeScanner::start().await;
    h.button_after(Duration::from_millis(100));
    let mut c = chan(&ep).await;
    let st = Status(c.cmd(&cdb::status(0x30), 0x30, &[], T).await.unwrap().data);
    assert!(!st.button_requested());
    tokio::time::sleep(Duration::from_millis(150)).await;
    let st = Status(c.cmd(&cdb::status(0x30), 0x30, &[], T).await.unwrap().data);
    assert_eq!(st.0[4] & 1, 1); // one-poll pulse
    assert_eq!(st.job_byte(), 0x20);
    let st = Status(c.cmd(&cdb::status(0x30), 0x30, &[], T).await.unwrap().data);
    assert_eq!(st.0[4] & 1, 0);
    assert_eq!(st.job_byte(), 0x20);
    c.cmd(&cdb::open_session(true), 8, &[], T).await.unwrap();
    c.cmd(&cdb::release(), 0, &[], T).await.unwrap();
    let st = Status(c.cmd(&cdb::status(0x30), 0x30, &[], T).await.unwrap().data);
    assert_eq!(st.job_byte(), 0);
}

#[tokio::test]
async fn discovery_answers_probe() {
    let (ep, _h) = FakeScanner::start().await;
    let u = tokio::net::UdpSocket::bind((LOCAL, 0)).await.unwrap();
    u.send_to(
        &lectoscan_proto::probe::probe(LOCAL, MAC, 0),
        (ep.ip, ep.discovery_port),
    )
    .await
    .unwrap();
    let mut buf = [0u8; 512];
    let (n, _) = tokio::time::timeout(T, u.recv_from(&mut buf))
        .await
        .unwrap()
        .unwrap();
    let p = lectoscan_proto::probe::parse_probe_reply(&buf[..n]).unwrap();
    assert_eq!((n, p.model.as_str()), (144, "ScanSnap iX1600"));
    assert_eq!(
        (p.scan_port, p.control_port),
        (ep.scan_port, ep.control_port)
    );
}

#[tokio::test]
async fn control_gives_none_when_the_scanner_stays_silent() {
    let (ep, h) = FakeScanner::start().await;
    h.stall_control(CMD_NAME);
    // in real time with a short wait: with the clock paused, the connect inside `control` could
    // see its own timeout pass before the system completes it (macOS)
    let r = control(&ep, &ctl(CMD_NAME, &[]), Duration::from_millis(300))
        .await
        .unwrap();
    assert_eq!(r, None);
}

#[tokio::test]
async fn reachable_sees_a_listening_port() {
    let l = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let port = l.local_addr().unwrap().port();
    assert!(lectoscan_net::reachable(Ipv4Addr::LOCALHOST, port, Duration::from_millis(1500)).await);
}

#[tokio::test]
async fn reachable_answers_quickly_when_nobody_listens() {
    // a port that was just free: refused at once, well within the wait
    let port = {
        let l = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        l.local_addr().unwrap().port()
    };
    let t = std::time::Instant::now();
    assert!(
        !lectoscan_net::reachable(Ipv4Addr::LOCALHOST, port, Duration::from_millis(1500)).await
    );
    assert!(
        t.elapsed() < Duration::from_millis(1600),
        "{:?}",
        t.elapsed()
    );
}
