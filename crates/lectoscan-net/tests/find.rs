use std::net::{Ipv4Addr, SocketAddr};
use std::time::Duration;

use lectoscan_net::fake::{FakeReply, FakeScanner};
use lectoscan_net::{discover, find_scanners};
use lectoscan_proto::probe::{Dialect, ReplyFormat};

fn target(port: u16) -> SocketAddr {
    SocketAddr::from((Ipv4Addr::LOCALHOST, port))
}

#[tokio::test]
async fn finds_the_fake_scanner() {
    let (ep, _h) = FakeScanner::start().await;
    let found = find_scanners(&[target(ep.discovery_port)], Duration::from_millis(500)).await;
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].ip, Ipv4Addr::LOCALHOST);
    assert_eq!(found[0].reply.model.as_deref(), Some("ScanSnap iX1600"));
    assert_eq!(found[0].reply.dialect(), Some(Dialect::Ssnr));
    assert_eq!(found[0].reply.scan_port, Some(ep.scan_port));
    assert_eq!(found[0].reply.control_port, Some(ep.control_port));
    assert!(found[0].supported());
}

#[tokio::test]
async fn nothing_there_gives_an_empty_list() {
    let sock = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let silent = sock.local_addr().unwrap();
    let found = find_scanners(&[silent], Duration::from_millis(300)).await;
    assert!(found.is_empty());
}

#[tokio::test]
async fn duplicates_are_merged() {
    let (ep, _h) = FakeScanner::start().await;
    let t = target(ep.discovery_port);
    let found = find_scanners(&[t, t], Duration::from_millis(500)).await;
    assert_eq!(found.len(), 1);
}

#[tokio::test]
async fn a_silent_target_does_not_hide_a_real_scanner() {
    let (ep, _h) = FakeScanner::start().await;
    let silent = {
        let s = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        s.local_addr().unwrap() // dropped: nobody listens, Windows answers with port unreachable
    };
    let found = find_scanners(
        &[silent, target(ep.discovery_port)],
        Duration::from_millis(500),
    )
    .await;
    assert_eq!(found.len(), 1, "{found:?}");
}

#[tokio::test]
async fn all_three_probes_go_out_in_scansnap_homes_order_three_times() {
    let (ep, h) = FakeScanner::start().await;
    find_scanners(&[target(ep.discovery_port)], Duration::from_millis(900)).await;
    let round = [*b"VENS", *b"ssNR", *b"V2ss"];
    assert_eq!(h.probes_received(), round.repeat(3));
}

#[tokio::test]
async fn a_short_search_sends_one_round() {
    let (ep, h) = FakeScanner::start().await;
    find_scanners(&[target(ep.discovery_port)], Duration::from_millis(200)).await;
    assert_eq!(h.probes_received(), [*b"VENS", *b"ssNR", *b"V2ss"]);
}

#[tokio::test]
async fn each_dialect_is_found_and_marked_supported_or_not() {
    // the older VENS reply of the iX500 and iX100 is supported since 0.1.3
    let cases = [
        (
            FakeReply::Ix1300,
            ReplyFormat::Vens144,
            Some("ScanSnap iX1300"),
            false,
        ),
        (
            FakeReply::Ix500,
            ReplyFormat::Vens132,
            Some("ScanSnap iX500"),
            true,
        ),
        (
            FakeReply::Ix100,
            ReplyFormat::Vens132,
            Some("ScanSnap iX100"),
            true,
        ),
        (
            FakeReply::V2ss,
            ReplyFormat::V2ss,
            Some("ScanSnap iX2500"),
            false,
        ),
        (FakeReply::Unknown, ReplyFormat::Unknown, None, false),
    ];
    for (kind, format, model, supported) in cases {
        let (ep, h) = FakeScanner::start().await;
        h.answer_as(&[kind]);
        let found = find_scanners(&[target(ep.discovery_port)], Duration::from_millis(400)).await;
        assert_eq!(found.len(), 1, "{kind:?}: {found:?}");
        assert_eq!(found[0].reply.format, format, "{kind:?}");
        assert_eq!(found[0].reply.model.as_deref(), model, "{kind:?}");
        assert_eq!(found[0].supported(), supported, "{kind:?}");
    }
}

#[tokio::test]
async fn one_scanner_answering_several_probes_appears_once_as_supported() {
    let (ep, h) = FakeScanner::start().await;
    h.answer_as(&[FakeReply::V2ss, FakeReply::Ix1300, FakeReply::Ix1600]);
    let t = target(ep.discovery_port);
    let found = find_scanners(&[t], Duration::from_millis(500)).await;
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].supported());
    assert_eq!(found[0].reply.dialect(), Some(Dialect::Ssnr));
    let mut tags = found[0].tags.clone();
    tags.sort();
    assert_eq!(tags, [*b"V2ss", *b"VENS", *b"ssNR"]);
    // the raw list keeps one entry per kind of reply, not one per round
    let all = discover(&[t], Duration::from_millis(900)).await;
    assert_eq!(all.len(), 3, "{all:?}");
}

#[tokio::test]
async fn an_unknown_reply_is_kept() {
    let (ep, h) = FakeScanner::start().await;
    h.answer_as(&[FakeReply::Ix1600, FakeReply::Unknown]);
    let all = discover(&[target(ep.discovery_port)], Duration::from_millis(400)).await;
    assert!(
        all.iter()
            .any(|(_, r)| r.format == ReplyFormat::Unknown && &r.tag == b"XXXX"),
        "{all:?}"
    );
}

#[tokio::test]
async fn a_flood_of_different_replies_is_capped() {
    // a device that answers one probe with thousands of different datagrams
    let flooder = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let t = flooder.local_addr().unwrap();
    tokio::spawn(async move {
        let mut buf = [0u8; 64];
        let Ok((_, prober)) = flooder.recv_from(&mut buf).await else {
            return;
        };
        for i in 0u32..2000 {
            let mut reply = vec![0u8; 144];
            reply[0..4].copy_from_slice(b"ssNR");
            reply[140..144].copy_from_slice(&i.to_be_bytes());
            let _ = flooder.send_to(&reply, prober).await;
        }
    });
    let all = discover(&[t], Duration::from_millis(600)).await;
    assert!(!all.is_empty());
    assert!(all.len() <= lectoscan_net::MAX_REPLIES, "{}", all.len());
}
