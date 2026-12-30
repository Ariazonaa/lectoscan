//! Looking for scanners on the local network (DNS-SD).

use std::collections::HashMap;
use std::net::IpAddr;
use std::time::{Duration, Instant};

use mdns_sd::{ResolvedService, ServiceDaemon, ServiceEvent};

/// A scanner that answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// Its name for people.
    pub name: String,
    /// The same however its address changes; empty when it tells none.
    pub uuid: String,
    /// Where its eSCL documents are: `http://192.0.2.7:80/eSCL`.
    pub address: String,
}

const PLAIN: &str = "_uscan._tcp.local.";
const SECURE: &str = "_uscans._tcp.local.";

/// A web address for `ip`. A link-local IPv6 address says nothing without its adapter.
fn usable(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => !a.is_unspecified() && !a.is_loopback(),
        IpAddr::V6(a) => !a.is_unspecified() && !a.is_loopback() && !a.is_unicast_link_local(),
    }
}

fn entry(
    name: &str,
    ips: &[IpAddr],
    port: u16,
    txt: impl Fn(&str) -> Option<String>,
    secure: bool,
) -> Option<Found> {
    // IPv4 first: some scanners announce IPv6 and do not listen there
    let ip = ips
        .iter()
        .filter(|i| usable(i))
        .min_by_key(|i| i.is_ipv6())?;
    let host = match ip {
        IpAddr::V4(a) => a.to_string(),
        IpAddr::V6(a) => format!("[{a}]"),
    };
    let root = txt("rs").unwrap_or_default();
    let root = root.trim_matches('/');
    let root = if root.is_empty() { "eSCL" } else { root };
    let label = name.split("._uscan").next().unwrap_or(name);
    Some(Found {
        name: txt("ty")
            .filter(|t| !t.trim().is_empty())
            .unwrap_or_else(|| label.to_owned()),
        uuid: txt("UUID").unwrap_or_default().to_ascii_lowercase(),
        address: format!(
            "{}://{host}:{port}/{root}",
            if secure { "https" } else { "http" }
        ),
    })
}

fn of(s: &ResolvedService, secure: bool) -> Option<Found> {
    let ips: Vec<IpAddr> = s.get_addresses().iter().map(|a| a.to_ip_addr()).collect();
    let txt = |k: &str| s.get_property_val_str(k).map(str::to_owned);
    entry(s.get_fullname(), &ips, s.get_port(), txt, secure)
}

/// One entry per scanner: a device often announces itself with and without encryption, and on
/// several adapters. The plain one wins: a scanner's own certificate proves nothing.
fn once(all: Vec<Found>) -> Vec<Found> {
    let mut by: HashMap<String, Found> = HashMap::new();
    for f in all {
        let key = if f.uuid.is_empty() {
            f.name.clone()
        } else {
            f.uuid.clone()
        };
        let better = by
            .get(&key)
            .is_none_or(|old| old.address.starts_with("https:") && f.address.starts_with("http:"));
        if better {
            by.insert(key, f);
        }
    }
    let mut list: Vec<Found> = by.into_values().collect();
    list.sort_by(|a, b| (&a.name, &a.address).cmp(&(&b.name, &b.address)));
    list
}

/// Looks for scanners for `wait`; blocks that long. What Lectoscan itself offers is left out.
pub fn find(wait: Duration) -> Result<Vec<Found>, String> {
    let failed = |e: mdns_sd::Error| format!("multicast DNS: {e}");
    let daemon = ServiceDaemon::new().map_err(failed)?;
    let plain = daemon.browse(PLAIN).map_err(failed)?;
    let secure = daemon.browse(SECURE).map_err(failed)?;
    let until = Instant::now() + wait;
    let mut all = Vec::new();
    while Instant::now() < until {
        for (rx, is_secure) in [(&plain, false), (&secure, true)] {
            while let Ok(e) = rx.recv_timeout(Duration::from_millis(50)) {
                if let ServiceEvent::ServiceResolved(s) = e {
                    all.extend(of(&s, is_secure));
                }
            }
        }
    }
    let _ = daemon.shutdown();
    all.retain(|f| !f.name.contains("Lectoscan"));
    Ok(once(all))
}

/// Whether `ip` can be a scanner's: one on the internet is none.
fn at_home(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(a) => {
            // 100.64/10: private networks over the internet (Tailscale)
            let shared = a.octets()[0] == 100 && a.octets()[1] & 0xc0 == 64;
            a.is_private() || a.is_link_local() || a.is_loopback() || shared
        }
        IpAddr::V6(a) => a.is_loopback() || a.is_unique_local() || a.is_unicast_link_local(),
    }
}

/// The addresses to try for what somebody typed: an IP address, with or without a port, or a
/// whole web address with one. Empty for anything else: names and the internet are never asked.
fn tries(typed: &str) -> Vec<String> {
    let typed = typed.trim().trim_end_matches('/');
    if let Ok(ip) = typed.parse::<IpAddr>() {
        if !at_home(ip) {
            return Vec::new();
        }
        let host = match ip {
            IpAddr::V4(a) => a.to_string(),
            IpAddr::V6(a) => format!("[{a}]"),
        };
        return vec![
            format!("http://{host}:80/eSCL"),
            format!("http://{host}:8080/eSCL"),
            format!("https://{host}:443/eSCL"),
        ];
    }
    let whole = if typed.contains("://") {
        typed.to_owned()
    } else {
        format!("http://{typed}")
    };
    let Ok(url) = reqwest::Url::parse(&whole) else {
        return Vec::new();
    };
    let host = url.host_str().unwrap_or_default();
    let ip = host.trim_start_matches('[').trim_end_matches(']').parse();
    if !matches!(url.scheme(), "http" | "https") || !ip.is_ok_and(at_home) {
        return Vec::new();
    }
    let port = url.port_or_known_default().unwrap_or(80);
    let path = match url.path() {
        "/" => "/eSCL",
        p => p,
    };
    vec![format!("{}://{host}:{port}{path}", url.scheme())]
}

/// Whether `typed` is an address a scanner can have (see [`at`]).
pub fn is_address(typed: &str) -> bool {
    !tries(typed).is_empty()
}

/// Asks at an address somebody typed, for where the search does not reach (another network, a
/// Docker container).
pub async fn at(typed: &str) -> Result<Found, lectoscan_net::Error> {
    let mut last = lectoscan_net::Error::Protocol("not an address of the local network".into());
    for address in tries(typed) {
        match crate::Scanner::open(&address).await {
            Ok(s) => {
                let c = s.capabilities();
                return Ok(Found {
                    name: c.name.clone(),
                    uuid: c.uuid.clone(),
                    address,
                });
            }
            Err(e) => last = e,
        }
    }
    Err(last)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_addresses_of_the_local_network_are_asked() {
        assert_eq!(
            tries(" 192.0.2.7 "),
            [] as [&str; 0],
            "for examples only, no home network"
        );
        assert_eq!(
            tries("10.0.0.7"),
            [
                "http://10.0.0.7:80/eSCL",
                "http://10.0.0.7:8080/eSCL",
                "https://10.0.0.7:443/eSCL"
            ]
        );
        for (typed, is) in [
            ("10.0.0.7:8090", "http://10.0.0.7:8090/eSCL"),
            ("http://10.0.0.7/", "http://10.0.0.7:80/eSCL"),
            ("https://10.0.0.7/eSCL2/", "https://10.0.0.7:443/eSCL2"),
            ("[fd00::7]:80", "http://[fd00::7]:80/eSCL"),
        ] {
            assert_eq!(tries(typed), [is], "{typed}");
        }
        for bad in [
            "",
            "printer",
            "printer.local",
            "8.8.8.8",
            "http://example.com/eSCL",
            "ftp://10.0.0.7",
            "http://8.8.8.8",
            "http://10.0.0.7@example.com/",
        ] {
            assert!(!is_address(bad), "{bad}");
        }
    }

    fn found(txt: &[(&str, &str)], ips: &[&str], secure: bool) -> Option<Found> {
        let ips: Vec<IpAddr> = ips.iter().map(|i| i.parse().unwrap()).collect();
        let get = |k: &str| {
            txt.iter()
                .find(|(n, _)| *n == k)
                .map(|(_, v)| (*v).to_owned())
        };
        entry("Made-up Jet._uscan._tcp.local.", &ips, 8080, get, secure)
    }

    #[test]
    fn an_entry_becomes_an_address() {
        let f = found(
            &[
                ("ty", "Made-up Jet 100"),
                ("rs", "/eSCL/"),
                ("UUID", "AB-1"),
            ],
            &["fe80::1", "2001:db8::7", "192.0.2.7"],
            false,
        )
        .unwrap();
        assert_eq!(f.address, "http://192.0.2.7:8080/eSCL");
        assert_eq!(
            (f.name.as_str(), f.uuid.as_str()),
            ("Made-up Jet 100", "ab-1")
        );
        // nothing but the address: still a scanner
        let f = found(&[], &["2001:db8::7"], true).unwrap();
        assert_eq!(f.address, "https://[2001:db8::7]:8080/eSCL");
        assert_eq!(f.name, "Made-up Jet");
        assert_eq!(found(&[], &["fe80::1"], false), None);
    }

    #[test]
    fn a_scanner_is_listed_once() {
        let f = |uuid: &str, address: &str| Found {
            name: "Jet".into(),
            uuid: uuid.into(),
            address: address.into(),
        };
        let list = once(vec![
            f("a", "https://192.0.2.7:443/eSCL"),
            f("a", "http://192.0.2.7:80/eSCL"),
            f("b", "https://192.0.2.8:443/eSCL"),
        ]);
        let got: Vec<&str> = list.iter().map(|f| f.address.as_str()).collect();
        assert_eq!(
            got,
            ["http://192.0.2.7:80/eSCL", "https://192.0.2.8:443/eSCL"]
        );
    }
}
