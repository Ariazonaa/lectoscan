use std::net::{Ipv4Addr, SocketAddr};
use std::time::Duration;

use onyxscan_net::fake::FakeScanner;
use onyxscan_net::find_scanners;

#[tokio::test]
async fn finds_the_fake_scanner() {
    let (ep, _h) = FakeScanner::start().await;
    let target = SocketAddr::from((Ipv4Addr::LOCALHOST, ep.discovery_port));
    let found = find_scanners(&[target], Duration::from_millis(500)).await;
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].0, Ipv4Addr::LOCALHOST);
    assert_eq!(found[0].1.model, "ScanSnap iX1600");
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
    let target = SocketAddr::from((Ipv4Addr::LOCALHOST, ep.discovery_port));
    let found = find_scanners(&[target, target], Duration::from_millis(500)).await;
    assert_eq!(found.len(), 1);
}

#[tokio::test]
async fn a_silent_target_does_not_hide_a_real_scanner() {
    let (ep, _h) = FakeScanner::start().await;
    let silent = {
        let s = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        s.local_addr().unwrap() // dropped: nobody listens, Windows answers with port unreachable
    };
    let target = SocketAddr::from((Ipv4Addr::LOCALHOST, ep.discovery_port));
    let found = find_scanners(&[silent, target], Duration::from_millis(500)).await;
    assert_eq!(found.len(), 1, "{found:?}");
}
