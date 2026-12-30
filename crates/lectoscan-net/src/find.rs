//! Finding scanners on the network with the discovery probes (UDP 52217).
//!
//! A scanner that currently holds a session with another host (or just ended one) does not answer
//! for a while, so callers should fall back to a remembered address.

use std::net::{Ipv4Addr, SocketAddr, UdpSocket as StdUdp};
use std::time::Duration;

use lectoscan_proto::probe::{Dialect, Discovery, parse_discovery_reply, probe_for};
use tokio::net::UdpSocket;

use crate::host::listen_for;

/// The local IPv4 address used to reach `target` (no packet is sent).
fn local_ip_for(target: SocketAddr) -> Ipv4Addr {
    let ip = StdUdp::bind((listen_for([target.ip()]), 0)).and_then(|s| {
        s.set_broadcast(true)?;
        s.connect(target)?;
        s.local_addr()
    });
    match ip {
        Ok(SocketAddr::V4(a)) => *a.ip(),
        _ => Ipv4Addr::UNSPECIFIED,
    }
}

/// Rounds of probes per search and the time between them (ScanSnap Home: three, 0.3 s apart,
/// per the scansnack write-up): a busy scanner may miss a single broadcast.
const ROUNDS: u32 = 3;
const ROUND_GAP: Duration = Duration::from_millis(300);

/// Different replies kept per search at most. Any device on the network can answer, also with
/// a flood of datagrams that all differ; a real network has a handful of scanners with up to
/// three replies each.
pub const MAX_REPLIES: usize = 256;

/// One scanner found by [`find_scanners`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// The address it answered from.
    pub ip: Ipv4Addr,
    /// Its most useful reply (an `ssNR` ScanSnap before `VENS`, `V2ss` and unknown replies).
    pub reply: Discovery,
    /// The tags of all its different replies, in the order they arrived.
    pub tags: Vec<[u8; 4]>,
}

impl Found {
    /// Whether Lectoscan can connect to it (an `ssNR` ScanSnap).
    pub fn supported(&self) -> bool {
        self.reply.supported()
    }
}

/// Sends the three discovery probes (`VENS`, `ssNR`, `V2ss`, in ScanSnap Home's order) to every
/// target (unicast or broadcast addresses) and returns every different reply that arrives within
/// `wait`, with the address it came from. Replies of any kind are kept, unknown ones too; a
/// scanner that answers the repeated probes with the same bytes appears once per kind of reply.
/// At most [`MAX_REPLIES`] replies are kept; later ones are ignored.
pub async fn discover(targets: &[SocketAddr], wait: Duration) -> Vec<(Ipv4Addr, Discovery)> {
    let own = listen_for(targets.iter().map(SocketAddr::ip));
    let Ok(sock) = UdpSocket::bind((own, 0)).await else {
        return Vec::new();
    };
    let _ = sock.set_broadcast(true);
    let ports: Vec<u16> = targets.iter().map(SocketAddr::port).collect();
    let start = tokio::time::Instant::now();
    let deadline = start + wait;
    let mut rounds_sent = 0;
    let mut replies: Vec<(Ipv4Addr, Discovery)> = Vec::new();
    let mut buf = [0u8; 2048];
    loop {
        if rounds_sent < ROUNDS && start + ROUND_GAP * rounds_sent <= tokio::time::Instant::now() {
            for &t in targets {
                let ip = local_ip_for(t);
                for d in Dialect::ALL {
                    crate::lan::note(&sock.send_to(&probe_for(d, ip, [0; 6], 0), t).await);
                }
            }
            rounds_sent += 1;
        }
        let until = if rounds_sent < ROUNDS {
            deadline.min(start + ROUND_GAP * rounds_sent)
        } else {
            deadline
        };
        let (n, from) = match tokio::time::timeout_at(until, sock.recv_from(&mut buf)).await {
            Err(_) if until < deadline => continue,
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
        let SocketAddr::V4(from) = from else { continue };
        // only answers from a discovery port count (the socket gets nothing else, but be sure)
        if !ports.contains(&from.port()) || replies.len() >= MAX_REPLIES {
            continue;
        }
        let Some(reply) = parse_discovery_reply(&buf[..n]) else {
            continue;
        };
        if !replies
            .iter()
            .any(|(ip, r)| ip == from.ip() && r.raw == reply.raw)
        {
            replies.push((*from.ip(), reply));
        }
    }
    replies
}

/// Merges the replies of [`discover`] per address: each scanner appears once, with its most
/// useful reply. Supported scanners come first, otherwise in the order they answered.
pub fn merge(replies: Vec<(Ipv4Addr, Discovery)>) -> Vec<Found> {
    let mut found: Vec<Found> = Vec::new();
    for (ip, reply) in replies {
        match found.iter_mut().find(|f| f.ip == ip) {
            Some(f) => {
                if !f.tags.contains(&reply.tag) {
                    f.tags.push(reply.tag);
                }
                if reply.better_than(&f.reply) {
                    f.reply = reply;
                }
            }
            None => found.push(Found {
                ip,
                tags: vec![reply.tag],
                reply,
            }),
        }
    }
    // stable: keeps the order of arrival within each group
    found.sort_by_key(|f| !f.supported());
    found
}

/// Searches with all three probes (see [`discover`]) and returns each scanner once, with the
/// address it answered from; supported ones (see [`Found::supported`]) first.
pub async fn find_scanners(targets: &[SocketAddr], wait: Duration) -> Vec<Found> {
    merge(discover(targets, wait).await)
}
