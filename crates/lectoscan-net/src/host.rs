//! Facts about this computer's network: own addresses for the search, the MAC of the card that
//! reaches the scanner. Works the same on Windows and Linux.

use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};

/// Broadcast address of `ip` in a network with `mask`.
pub fn broadcast_of(ip: Ipv4Addr, mask: Ipv4Addr) -> Ipv4Addr {
    Ipv4Addr::from(u32::from(ip) | !u32::from(mask))
}

/// Own IPv4 addresses that can reach a LAN: not loopback, not link-local; with their netmask
/// and interface names (display name, adapter name).
fn lan_addresses() -> Vec<(Ipv4Addr, Ipv4Addr, String, String)> {
    let Ok(list) = if_addrs::get_if_addrs() else {
        return Vec::new();
    };
    list.into_iter()
        .filter_map(|i| match i.addr {
            if_addrs::IfAddr::V4(a) if !a.ip.is_loopback() && !a.ip.is_link_local() => {
                // Windows has a display name and an adapter name; elsewhere there is one name
                #[cfg(windows)]
                let adapter = i.adapter_name;
                #[cfg(not(windows))]
                let adapter = i.name.clone();
                Some((a.ip, a.netmask, i.name, adapter))
            }
            _ => None,
        })
        .collect()
}

/// Broadcast targets: 255.255.255.255 and the broadcast address of each own network.
pub fn discovery_targets(port: u16) -> Vec<SocketAddr> {
    let mut t = vec![SocketAddr::from((Ipv4Addr::BROADCAST, port))];
    for (ip, mask, _, _) in lan_addresses() {
        let b = SocketAddr::from((broadcast_of(ip, mask), port));
        if !t.contains(&b) {
            t.push(b);
        }
    }
    t
}

/// The own address to listen on for what comes from `peers`: every one, or only this computer's
/// when all of them are on it (the test scanners). The firewall asks about a program that listens
/// on the network, and tests are new programs all the time.
pub(crate) fn listen_for(peers: impl IntoIterator<Item = IpAddr>) -> Ipv4Addr {
    let mut peers = peers.into_iter().peekable();
    if peers.peek().is_some() && peers.all(|p| p.is_loopback()) {
        Ipv4Addr::LOCALHOST
    } else {
        Ipv4Addr::UNSPECIFIED
    }
}

/// The own address the system would use to reach `ip` (no packet is sent).
fn local_ip_towards(ip: Ipv4Addr) -> Option<Ipv4Addr> {
    let s = UdpSocket::bind((listen_for([ip.into()]), 0)).ok()?;
    s.connect((ip, 9)).ok()?;
    match s.local_addr().ok()? {
        SocketAddr::V4(a) => Some(*a.ip()),
        SocketAddr::V6(_) => None,
    }
}

/// MAC of the network card that reaches `ip`; `None` if it cannot be read.
pub fn adapter_mac(ip: Ipv4Addr) -> Option<[u8; 6]> {
    let local = local_ip_towards(ip)?;
    let (_, _, name, adapter) = lan_addresses().into_iter().find(|a| a.0 == local)?;
    let mac = mac_address::mac_address_by_name(&name)
        .ok()
        .flatten()
        .or_else(|| mac_address::mac_address_by_name(&adapter).ok().flatten())?
        .bytes();
    mac.iter().any(|&b| b != 0).then_some(mac)
}

/// A random locally administered MAC (`02:…`) for when the real one cannot be read.
pub fn random_mac() -> [u8; 6] {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u32(std::process::id());
    let r = h.finish().to_be_bytes();
    [0x02, r[0], r[1], r[2], r[3], r[4]]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_scanners_on_this_computer_are_heard_on_it_alone() {
        let ip = |s: &str| s.parse::<IpAddr>().unwrap();
        for (peers, want) in [
            (vec!["127.0.0.1"], Ipv4Addr::LOCALHOST),
            (vec!["127.0.0.1", "127.0.0.2"], Ipv4Addr::LOCALHOST),
            (vec!["192.0.2.7"], Ipv4Addr::UNSPECIFIED),
            (vec!["127.0.0.1", "192.0.2.255"], Ipv4Addr::UNSPECIFIED),
            (vec![], Ipv4Addr::UNSPECIFIED),
        ] {
            assert_eq!(listen_for(peers.iter().map(|p| ip(p))), want, "{peers:?}");
        }
    }

    #[test]
    fn broadcast_follows_the_netmask() {
        let ip = Ipv4Addr::new(192, 0, 2, 41);
        assert_eq!(
            broadcast_of(ip, Ipv4Addr::new(255, 255, 255, 0)),
            Ipv4Addr::new(192, 0, 2, 255)
        );
        assert_eq!(
            broadcast_of(Ipv4Addr::new(10, 1, 2, 3), Ipv4Addr::new(255, 255, 0, 0)),
            Ipv4Addr::new(10, 1, 255, 255)
        );
    }

    #[test]
    fn targets_start_with_the_global_broadcast_and_skip_loopback() {
        let t = discovery_targets(52217);
        assert_eq!(t[0], SocketAddr::from((Ipv4Addr::BROADCAST, 52217)));
        assert!(t.iter().all(|a| !a.ip().is_loopback()));
    }

    #[test]
    fn random_mac_is_locally_administered() {
        assert_eq!(random_mac()[0], 0x02);
    }
}
