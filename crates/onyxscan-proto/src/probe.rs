//! Discovery probe and its reply.

use std::net::Ipv4Addr;

use crate::frame::MAGIC;

/// Length of the probe datagram.
pub const PROBE_LEN: usize = 32;
/// Length of a full probe reply.
pub const PROBE_REPLY_LEN: usize = 144;

/// Builds the 32-byte discovery probe (also used as heartbeat with seq 1).
pub fn probe(host_ip: Ipv4Addr, host_mac: [u8; 6], seq: u32) -> [u8; 32] {
    let mut b = [0u8; 32];
    b[0..4].copy_from_slice(&MAGIC);
    b[4..8].copy_from_slice(&seq.to_be_bytes());
    b[8..12].copy_from_slice(&host_ip.octets());
    b[12..18].copy_from_slice(&host_mac);
    b[22..24].copy_from_slice(&[0x00, 0xff]);
    b[24..26].copy_from_slice(&[0x01, 0x00]);
    b
}

/// What a scanner announces in answer to a probe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeReply {
    /// Model name, e.g. `ScanSnap iX1600`.
    pub model: String,
    /// TCP port of the scan channel.
    pub scan_port: u16,
    /// TCP port of the control channel.
    pub control_port: u16,
}

/// Parses a probe reply; `None` if too short or the magic is wrong.
pub fn parse_probe_reply(b: &[u8]) -> Option<ProbeReply> {
    if b.len() < 120 || b[0..4] != MAGIC {
        return None;
    }
    let port = |o: usize| u16::try_from(u32::from_be_bytes(b[o..o + 4].try_into().ok()?)).ok();
    let raw = &b[104..120];
    let end = raw
        .iter()
        .rposition(|&c| c != 0 && c != b' ')
        .map_or(0, |i| i + 1);
    Some(ProbeReply {
        model: String::from_utf8_lossy(&raw[..end]).into_owned(),
        scan_port: port(20)?,
        control_port: port(24)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_layout() {
        let p = probe(Ipv4Addr::new(192, 0, 2, 7), [1, 2, 3, 4, 5, 6], 1);
        assert_eq!(&p[0..4], b"ssNR");
        assert_eq!(p[4..8], [0, 0, 0, 1]);
        assert_eq!(p[8..12], [192, 0, 2, 7]);
        assert_eq!(p[12..18], [1, 2, 3, 4, 5, 6]);
        assert_eq!(p[18..22], [0; 4]);
        assert_eq!(p[22..26], [0x00, 0xff, 0x01, 0x00]);
        assert!(p[26..].iter().all(|&x| x == 0));
    }

    fn reply() -> Vec<u8> {
        let mut r = vec![0u8; 144];
        r[0..4].copy_from_slice(b"ssNR");
        r[16..20].copy_from_slice(&[192, 0, 2, 50]);
        r[20..24].copy_from_slice(&53218u32.to_be_bytes());
        r[24..28].copy_from_slice(&53219u32.to_be_bytes());
        r[104..119].copy_from_slice(b"ScanSnap iX1600");
        r
    }

    #[test]
    fn parses_reply() {
        let p = parse_probe_reply(&reply()).unwrap();
        assert_eq!(p.model, "ScanSnap iX1600");
        assert_eq!(p.scan_port, 53218);
        assert_eq!(p.control_port, 53219);
    }

    #[test]
    fn trims_nul_and_spaces() {
        let mut r = reply();
        r[119] = b' ';
        r[104..119].copy_from_slice(b"ScanSnap iX1600");
        r[115..119].copy_from_slice(b"  \0\0");
        let p = parse_probe_reply(&r).unwrap();
        assert_eq!(p.model, "ScanSnap iX");
        let mut r2 = reply();
        r2[119] = 0;
        assert_eq!(parse_probe_reply(&r2).unwrap().model, "ScanSnap iX1600");
    }

    #[test]
    fn rejects_short_or_bad_magic() {
        assert!(parse_probe_reply(&reply()[..119]).is_none());
        let mut r = reply();
        r[0] = b'x';
        assert!(parse_probe_reply(&r).is_none());
    }
}
