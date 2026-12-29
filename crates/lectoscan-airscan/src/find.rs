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

#[cfg(test)]
mod tests {
    use super::*;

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
