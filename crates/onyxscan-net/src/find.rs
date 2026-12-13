//! Finding scanners on the network with the discovery probe (UDP 52217).
//!
//! A scanner that currently holds a session with another host (or just ended one) does not answer
//! for a while, so callers should fall back to a remembered address.

use std::net::{Ipv4Addr, SocketAddr, UdpSocket as StdUdp};
use std::time::Duration;

use onyxscan_proto::probe::{ProbeReply, parse_probe_reply, probe};
use tokio::net::UdpSocket;

/// The local IPv4 address used to reach `target` (no packet is sent).
fn local_ip_for(target: SocketAddr) -> Ipv4Addr {
    let ip = StdUdp::bind("0.0.0.0:0").and_then(|s| {
        s.set_broadcast(true)?;
        s.connect(target)?;
        s.local_addr()
    });
    match ip {
        Ok(SocketAddr::V4(a)) => *a.ip(),
        _ => Ipv4Addr::UNSPECIFIED,
    }
}

/// Sends the discovery probe to every target (unicast or broadcast addresses) and collects the
/// ScanSnap replies that arrive within `wait`. Each scanner appears once, with the address it
/// answered from.
pub async fn find_scanners(targets: &[SocketAddr], wait: Duration) -> Vec<(Ipv4Addr, ProbeReply)> {
    let Ok(sock) = UdpSocket::bind("0.0.0.0:0").await else {
        return Vec::new();
    };
    let _ = sock.set_broadcast(true);
    for &t in targets {
        let pkt = probe(local_ip_for(t), [0; 6], 0);
        let _ = sock.send_to(&pkt, t).await;
    }
    let mut found: Vec<(Ipv4Addr, ProbeReply)> = Vec::new();
    let mut buf = [0u8; 2048];
    let deadline = tokio::time::Instant::now() + wait;
    loop {
        let (n, from) = match tokio::time::timeout_at(deadline, sock.recv_from(&mut buf)).await {
            Err(_) => break,
            // Windows reports an ICMP "port unreachable" from a silent target as a receive error;
            // other scanners may still answer, so keep listening.
            Ok(Err(_)) => {
                // never spin: a persistent error would otherwise loop at full speed
                tokio::time::sleep(Duration::from_millis(20)).await;
                continue;
            }
            Ok(Ok(x)) => x,
        };
        let (SocketAddr::V4(from), Some(reply)) = (from, parse_probe_reply(&buf[..n])) else {
            continue;
        };
        if reply.model.starts_with("ScanSnap") && !found.iter().any(|(ip, _)| ip == from.ip()) {
            found.push((*from.ip(), reply));
        }
    }
    found
}
