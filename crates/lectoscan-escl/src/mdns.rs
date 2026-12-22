//! Announcing the scanner by multicast DNS (DNS-SD) as `_uscan._tcp`, with the TXT record of
//! the Mopria eSCL specification, so phones, Macs, SANE's `airscan` backend and Windows find it
//! without an address typed in. Plain HTTP only: no `_uscans._tcp` (no TLS).

use std::net::IpAddr;
use std::time::Duration;

use mdns_sd::{IfKind, ServiceDaemon, ServiceInfo};

use crate::xml;

/// The DNS-SD service type of eSCL over plain HTTP.
pub const SERVICE: &str = "_uscan._tcp.local.";

/// What is announced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Announcement {
    /// The instance name clients show.
    pub name: String,
    /// Stable per installation.
    pub uuid: String,
    /// The HTTP server's port.
    pub port: u16,
    /// The scanner reads both sides.
    pub duplex: bool,
}

impl Announcement {
    /// The host label announced for this machine: `lectoscan-` and the start of the UUID, so it
    /// never clashes with the machine's own name (which Avahi may announce).
    pub fn host_label(&self) -> String {
        let short: String = self
            .uuid
            .chars()
            .filter(char::is_ascii_hexdigit)
            .take(8)
            .collect::<String>()
            .to_ascii_lowercase();
        format!("lectoscan-{short}")
    }

    /// `host:port` under the announced host name, for addresses in documents.
    pub fn authority(&self) -> String {
        format!("{}.local:{}", self.host_label(), self.port)
    }

    /// The TXT record: version 1, the model, the eSCL root, the icon, the formats, colour modes
    /// and inputs offered, and the UUID.
    pub fn txt(&self) -> Vec<(&'static str, String)> {
        vec![
            ("txtvers", "1".to_owned()),
            ("ty", self.name.clone()),
            ("rs", "eSCL".to_owned()),
            ("vers", xml::VERSION.to_owned()),
            (
                "representation",
                format!("http://{}/eSCL/icon.png", self.authority()),
            ),
            ("pdl", "application/pdf,image/jpeg".to_owned()),
            ("cs", "color,grayscale,binary".to_owned()),
            ("is", "adf".to_owned()),
            ("duplex", if self.duplex { "T" } else { "F" }.to_owned()),
            ("UUID", self.uuid.clone()),
            // the same UUID under the key some IPP clients look for
            ("duuid", self.uuid.clone()),
        ]
    }
}

/// A running announcement; [`stop`](Announcer::stop) takes it back.
pub struct Announcer {
    daemon: ServiceDaemon,
    fullname: String,
}

impl Announcer {
    /// Announces `a` on every network adapter (their addresses as they change), or with `bind`
    /// only on that address's adapter.
    pub fn start(a: &Announcement, bind: Option<IpAddr>) -> Result<Announcer, String> {
        let daemon = ServiceDaemon::new().map_err(|e| format!("multicast DNS: {e}"))?;
        let txt = a.txt();
        let host = format!("{}.local.", a.host_label());
        let info = match bind.filter(|ip| !ip.is_unspecified()) {
            Some(ip) => {
                daemon
                    .disable_interface(IfKind::All)
                    .and_then(|()| daemon.enable_interface(IfKind::Addr(ip)))
                    .map_err(|e| format!("multicast DNS: {e}"))?;
                ServiceInfo::new(SERVICE, &a.name, &host, ip, a.port, &txt[..])
            }
            None => ServiceInfo::new(SERVICE, &a.name, &host, "", a.port, &txt[..])
                .map(ServiceInfo::enable_addr_auto),
        }
        .map_err(|e| format!("multicast DNS: {e}"))?;
        let fullname = info.get_fullname().to_owned();
        daemon
            .register(info)
            .map_err(|e| format!("multicast DNS: {e}"))?;
        Ok(Announcer { daemon, fullname })
    }

    /// Says goodbye on the network (clients drop the scanner at once) and ends the responder.
    pub fn stop(self) {
        if let Ok(rx) = self.daemon.unregister(&self.fullname) {
            let _ = rx.recv_timeout(Duration::from_secs(2));
        }
        if let Ok(rx) = self.daemon.shutdown() {
            let _ = rx.recv_timeout(Duration::from_secs(2));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn announcement() -> Announcement {
        Announcement {
            name: "ScanSnap iX1600 (Lectoscan)".to_owned(),
            uuid: "4F1C2D3E-0000-4000-8000-00000000ABCD".to_owned(),
            port: 8080,
            duplex: true,
        }
    }

    #[test]
    fn txt_record() {
        let a = announcement();
        assert_eq!(a.host_label(), "lectoscan-4f1c2d3e");
        let record = a.txt();
        let txt: Vec<(&str, &str)> = record.iter().map(|(k, v)| (*k, v.as_str())).collect();
        assert_eq!(
            txt,
            [
                ("txtvers", "1"),
                ("ty", "ScanSnap iX1600 (Lectoscan)"),
                ("rs", "eSCL"),
                ("vers", "2.63"),
                (
                    "representation",
                    "http://lectoscan-4f1c2d3e.local:8080/eSCL/icon.png"
                ),
                ("pdl", "application/pdf,image/jpeg"),
                ("cs", "color,grayscale,binary"),
                ("is", "adf"),
                ("duplex", "T"),
                ("UUID", "4F1C2D3E-0000-4000-8000-00000000ABCD"),
                ("duuid", "4F1C2D3E-0000-4000-8000-00000000ABCD"),
            ]
        );
        let one_side = Announcement {
            duplex: false,
            ..announcement()
        };
        assert!(one_side.txt().contains(&("duplex", "F".to_owned())));
        // every string fits a TXT record's length byte
        for (k, v) in a.txt() {
            assert!(k.len() + 1 + v.len() <= 255);
        }
    }

    #[test]
    fn service_record_is_valid() {
        let a = announcement();
        let txt = a.txt();
        let info = ServiceInfo::new(
            SERVICE,
            &a.name,
            &format!("{}.local.", a.host_label()),
            "192.0.2.10",
            a.port,
            &txt[..],
        )
        .unwrap();
        assert_eq!(
            info.get_fullname(),
            "ScanSnap iX1600 (Lectoscan)._uscan._tcp.local."
        );
        assert_eq!(info.get_property_val_str("rs"), Some("eSCL"));
        assert_eq!(info.get_port(), 8080);
        assert_eq!(info.get_hostname(), "lectoscan-4f1c2d3e.local.");
    }
}
