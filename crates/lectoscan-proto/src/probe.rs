//! Discovery probe and its reply.
//!
//! ScanSnap Home looks for scanners with three probes on UDP 52217, one per network dialect:
//! `VENS` (iX1300, iX500, iX100), `ssNR` (iX1500, iX1600) and `V2ss` (model unknown). They share
//! one 32-byte layout and differ in the tag and a flag word. Facts on the `VENS` replies come from
//! the write-ups of scansnack (iX500, MIT) and ix1300-wifi (iX1300, MIT); see
//! `docs/scanners-scansnap-wifi.md`.

use std::net::Ipv4Addr;

use crate::frame::MAGIC;
use crate::model::{Api, Model};

/// Length of the probe datagram.
pub const PROBE_LEN: usize = 32;
/// Length of a full probe reply.
pub const PROBE_REPLY_LEN: usize = 144;
/// Length of the older `VENS` reply (iX500, iX100).
pub const VENS_OLD_REPLY_LEN: usize = 132;

/// A network dialect of the ScanSnap protocol, named by the tag its datagrams start with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Dialect {
    /// `ssNR`: iX1500, iX1600.
    Ssnr,
    /// `VENS`: iX1300 (newer layout), iX500 and iX100 (older layout).
    Vens,
    /// `V2ss`: sent by ScanSnap Home; which model answers it is unknown.
    V2ss,
}

impl Dialect {
    /// The probes in the order ScanSnap Home sends them.
    pub const ALL: [Dialect; 3] = [Dialect::Vens, Dialect::Ssnr, Dialect::V2ss];

    /// The tag at the start of the dialect's datagrams.
    pub fn magic(self) -> [u8; 4] {
        match self {
            Dialect::Ssnr => MAGIC,
            Dialect::Vens => *b"VENS",
            Dialect::V2ss => *b"V2ss",
        }
    }

    /// The flag word at offset 24 of the dialect's probe (the interface version for `VENS`).
    pub fn probe_flag(self) -> u16 {
        match self {
            Dialect::Vens => 0x0010,
            Dialect::Ssnr => 0x0100,
            Dialect::V2ss => 0x1000,
        }
    }

    /// The dialect a datagram starting with `tag` belongs to.
    pub fn from_magic(tag: &[u8]) -> Option<Dialect> {
        Dialect::ALL
            .into_iter()
            .find(|d| tag.get(..4) == Some(&d.magic()[..]))
    }

    /// The tag as text, e.g. `ssNR`.
    pub fn name(self) -> &'static str {
        match self {
            Dialect::Ssnr => "ssNR",
            Dialect::Vens => "VENS",
            Dialect::V2ss => "V2ss",
        }
    }
}

/// Builds the 32-byte discovery probe of `dialect`.
///
/// Byte-identical to ScanSnap Home's: host IP at 8, host MAC at 12, port field `0x00ff` at 22,
/// the dialect's flag at 24.
pub fn probe_for(dialect: Dialect, host_ip: Ipv4Addr, host_mac: [u8; 6], seq: u32) -> [u8; 32] {
    let mut b = [0u8; 32];
    b[0..4].copy_from_slice(&dialect.magic());
    b[4..8].copy_from_slice(&seq.to_be_bytes());
    b[8..12].copy_from_slice(&host_ip.octets());
    b[12..18].copy_from_slice(&host_mac);
    b[22..24].copy_from_slice(&[0x00, 0xff]);
    b[24..26].copy_from_slice(&dialect.probe_flag().to_be_bytes());
    b
}

/// Builds a 32-byte `ssNR` probe with its own flag word and port field: the iX1500's keep-alive
/// is seq 1, flag `0x1000` and the port it is sent from (scansnack `discovery.py` `Heartbeat`,
/// `build_probe`).
pub fn probe_with(
    host_ip: Ipv4Addr,
    host_mac: [u8; 6],
    seq: u32,
    port: u16,
    flag: u16,
) -> [u8; 32] {
    let mut b = probe_for(Dialect::Ssnr, host_ip, host_mac, seq);
    b[22..24].copy_from_slice(&port.to_be_bytes());
    b[24..26].copy_from_slice(&flag.to_be_bytes());
    b
}

/// Builds the 32-byte `ssNR` discovery probe (also used as heartbeat with seq 1).
pub fn probe(host_ip: Ipv4Addr, host_mac: [u8; 6], seq: u32) -> [u8; 32] {
    probe_for(Dialect::Ssnr, host_ip, host_mac, seq)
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

/// Parses an `ssNR` probe reply; `None` if too short or the magic is wrong.
pub fn parse_probe_reply(b: &[u8]) -> Option<ProbeReply> {
    if b.len() < 120 || b[0..4] != MAGIC {
        return None;
    }
    Some(ProbeReply {
        model: text_at(b, 104, 16)?,
        scan_port: port_at(b, 20)?,
        control_port: port_at(b, 24)?,
    })
}

/// The layout of a discovery reply.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReplyFormat {
    /// `ssNR`, 144 bytes (iX1500, iX1600).
    Ssnr,
    /// `VENS`, 144 bytes with serial number and password flag (iX1300).
    Vens144,
    /// `VENS`, 132 bytes with interface version; the serial only inside the device name (iX500,
    /// iX100).
    Vens132,
    /// `V2ss`, read as if it had the 144-byte layout of the others (unverified: no `V2ss` reply
    /// has been seen yet).
    V2ss,
    /// Unknown tag, or a known tag with a length no layout fits.
    Unknown,
}

impl ReplyFormat {
    /// Rank when one scanner answers several probes: the reply Lectoscan can use first.
    fn rank(self) -> u8 {
        match self {
            ReplyFormat::Ssnr => 0,
            ReplyFormat::Vens144 => 1,
            ReplyFormat::Vens132 => 2,
            ReplyFormat::V2ss => 3,
            ReplyFormat::Unknown => 4,
        }
    }
}

/// A discovery reply of any dialect, parsed as far as its layout is known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Discovery {
    /// The first four bytes as received (the dialect tag).
    pub tag: [u8; 4],
    /// The layout the reply was read with.
    pub format: ReplyFormat,
    /// Product name, e.g. `ScanSnap iX1600` (`None` for unknown replies).
    pub model: Option<String>,
    /// TCP port of the scan channel.
    pub scan_port: Option<u16>,
    /// TCP port of the control channel.
    pub control_port: Option<u16>,
    /// Interface version (older `VENS` reply: 6 or 4).
    pub interface_version: Option<u16>,
    /// Whether the scanner asks for a password (newer `VENS` reply).
    pub password: Option<bool>,
    /// The reply as received.
    pub raw: Vec<u8>,
}

impl Discovery {
    /// The dialect named by the tag, `None` for an unknown tag.
    pub fn dialect(&self) -> Option<Dialect> {
        Dialect::from_magic(&self.tag)
    }

    /// The tag as text (non-printable bytes as `.`).
    pub fn tag_text(&self) -> String {
        self.tag
            .iter()
            .map(|&c| {
                if c.is_ascii_graphic() {
                    char::from(c)
                } else {
                    '.'
                }
            })
            .collect()
    }

    /// The model profile Lectoscan has for this scanner: a reply naming a known model of its
    /// layout (see [`Model::by_name`]): an `ssNR` reply, a newer 144-byte `VENS` reply (iX1300,
    /// see [`crate::ix1300`]) or an older 132-byte `VENS` reply (iX500, iX100, iX110, see
    /// [`crate::ix500`]). `None` for other layouts and unknown models.
    pub fn known_model(&self) -> Option<&'static Model> {
        let name = self.model.as_deref()?;
        let of = |want: fn(&Model) -> bool| {
            Model::by_name(name).filter(|m| want(m) && name.starts_with("ScanSnap"))
        };
        match self.format {
            ReplyFormat::Ssnr => of(|m| m.dialect == Dialect::Ssnr),
            ReplyFormat::Vens144 => of(|m| m.api == Api::VensNew),
            ReplyFormat::Vens132 => of(|m| m.api == Api::VensOld),
            _ => None,
        }
    }

    /// Whether Lectoscan can connect to this scanner: a ScanSnap of a known model (iX1600,
    /// iX1500, iX2500, iX1300, iX500, iX100, iX110) that asks for no password in its reply (a
    /// password on the iX1300 is not supported yet; the older layout has no such flag, the
    /// iX500's password goes into its registration). Others are "not supported yet".
    pub fn supported(&self) -> bool {
        self.known_model().is_some() && self.password != Some(true)
    }

    /// The serial number (bytes 132..144 of an `ssNR` reply, snapctl `docs/protocol.md` section
    /// 2.2, and of the newer `VENS` reply, ix1300-wifi `PROTOCOL.md` 5.2), `None` when the reply
    /// is too short or the field is empty.
    pub fn serial(&self) -> Option<String> {
        if !matches!(self.format, ReplyFormat::Ssnr | ReplyFormat::Vens144) {
            return None;
        }
        text_at(&self.raw, 132, 12).filter(|s| !s.is_empty())
    }

    /// Whether another computer occupies the scanner (u16 at 144 of the 164-byte iX2500 reply;
    /// snapctl `docs/protocol.md` section 2.2). `None` for the 144-byte replies of the older
    /// models.
    pub fn occupied(&self) -> Option<bool> {
        if self.format != ReplyFormat::Ssnr {
            return None;
        }
        let b = self.raw.get(144..146)?;
        Some(b != [0, 0])
    }

    /// The `local_id` of the computer selected on the touch panel (bytes 148..164 of the
    /// iX2500 reply; snapctl `docs/protocol.md` section 2.2); all zero means none. `None` for
    /// shorter replies.
    pub fn panel_host(&self) -> Option<[u8; 16]> {
        if self.format != ReplyFormat::Ssnr {
            return None;
        }
        self.raw.get(148..164)?.try_into().ok()
    }

    /// Whether `self` should stand for the scanner rather than `other` (both from one address).
    pub fn better_than(&self, other: &Discovery) -> bool {
        (!self.supported(), self.format.rank()) < (!other.supported(), other.format.rank())
    }
}

/// A big-endian u32 port field at `o` that fits a TCP port.
fn port_at(b: &[u8], o: usize) -> Option<u16> {
    let v = u32::from_be_bytes(b.get(o..o + 4)?.try_into().ok()?);
    u16::try_from(v).ok()
}

/// A text field padded with NUL or spaces; `None` if the field is missing. Any device on the
/// network can answer a probe, and the name reaches the window, the log and the terminal: every
/// byte that is not printable ASCII becomes `?`.
fn text_at(b: &[u8], o: usize, len: usize) -> Option<String> {
    let raw = b.get(o..o + len)?;
    let end = raw
        .iter()
        .rposition(|&c| c != 0 && c != b' ')
        .map_or(0, |i| i + 1);
    Some(
        raw[..end]
            .iter()
            .map(|&c| {
                if c.is_ascii_graphic() || c == b' ' {
                    char::from(c)
                } else {
                    '?'
                }
            })
            .collect(),
    )
}

/// Parses a discovery reply of any dialect; `None` only for datagrams shorter than a tag.
///
/// Layouts (offsets in bytes, big endian):
/// - all known ones: scanner IP 16, scan port 20 (u32), control port 24 (u32), MAC 28, device
///   name 40 (64 bytes), product name 104 (16 bytes), registered host IP 120, host ID 124
/// - `ssNR` and newer `VENS` (144 bytes): serial number at 132; newer `VENS`: password flag 12
/// - older `VENS` (132 bytes): interface version 8 (u16), device type 10 (u16)
pub fn parse_discovery_reply(b: &[u8]) -> Option<Discovery> {
    let tag: [u8; 4] = b.get(..4)?.try_into().ok()?;
    let format = match Dialect::from_magic(&tag) {
        Some(Dialect::Ssnr) if b.len() >= 120 => ReplyFormat::Ssnr,
        Some(Dialect::Vens) if b.len() >= PROBE_REPLY_LEN => ReplyFormat::Vens144,
        Some(Dialect::Vens) if b.len() >= VENS_OLD_REPLY_LEN => ReplyFormat::Vens132,
        Some(Dialect::V2ss) if b.len() >= 120 => ReplyFormat::V2ss,
        _ => ReplyFormat::Unknown,
    };
    let known = format != ReplyFormat::Unknown;
    let model = if known { text_at(b, 104, 16) } else { None };
    let (scan_port, control_port) = if known {
        (port_at(b, 20), port_at(b, 24))
    } else {
        (None, None)
    };
    let interface_version = (format == ReplyFormat::Vens132)
        .then(|| u16::from_be_bytes([b[8], b[9]]))
        .filter(|&v| v != 0);
    let password = (format == ReplyFormat::Vens144).then(|| b[12..16] != [0; 4]);
    Some(Discovery {
        tag,
        format,
        model: model.filter(|m| !m.is_empty()),
        scan_port,
        control_port,
        interface_version,
        password,
        raw: b.to_vec(),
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

    #[test]
    fn probes_of_all_dialects_differ_only_in_tag_and_flag() {
        let ip = Ipv4Addr::new(192, 0, 2, 7);
        let ssnr = probe(ip, [0; 6], 0);
        let vens = probe_for(Dialect::Vens, ip, [0; 6], 0);
        let v2ss = probe_for(Dialect::V2ss, ip, [0; 6], 0);
        assert_eq!(&vens[0..4], b"VENS");
        assert_eq!(vens[24..26], [0x00, 0x10]);
        assert_eq!(&v2ss[0..4], b"V2ss");
        assert_eq!(v2ss[24..26], [0x10, 0x00]);
        for p in [vens, v2ss] {
            assert_eq!(p[4..24], ssnr[4..24]);
            assert_eq!(p[26..], ssnr[26..]);
        }
        assert_eq!(
            Dialect::ALL.map(Dialect::name),
            ["VENS", "ssNR", "V2ss"],
            "ScanSnap Home's order"
        );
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

    /// Newer `VENS` reply (iX1300 layout), made up.
    fn vens144(password: bool) -> Vec<u8> {
        let mut r = vec![0u8; 144];
        r[0..4].copy_from_slice(b"VENS");
        if password {
            r[12..16].copy_from_slice(&1u32.to_be_bytes());
        }
        r[16..20].copy_from_slice(&[192, 0, 2, 51]);
        r[20..24].copy_from_slice(&53218u32.to_be_bytes());
        r[24..28].copy_from_slice(&53219u32.to_be_bytes());
        r[28..34].copy_from_slice(&[0x02, 0, 0, 0, 0, 0x13]);
        r[40..57].copy_from_slice(b"iX1300-TEST000013");
        r[104..119].copy_from_slice(b"ScanSnap iX1300");
        r[132..144].copy_from_slice(b"TEST00000013");
        r
    }

    /// Older `VENS` reply (iX500 layout), made up: 132 bytes, name padded with spaces.
    fn vens132() -> Vec<u8> {
        let mut r = vec![0u8; 132];
        r[0..4].copy_from_slice(b"VENS");
        r[8..10].copy_from_slice(&6u16.to_be_bytes());
        r[10..12].copy_from_slice(&0x30u16.to_be_bytes());
        r[12..16].copy_from_slice(&[0xff; 4]);
        r[16..20].copy_from_slice(&[192, 0, 2, 52]);
        r[20..24].copy_from_slice(&53218u32.to_be_bytes());
        r[24..28].copy_from_slice(&53219u32.to_be_bytes());
        r[28..34].copy_from_slice(&[0x02, 0, 0, 0, 0, 0x05]);
        r[36..40].copy_from_slice(&4u32.to_be_bytes());
        r[40..56].copy_from_slice(b"iX500-TEST000005");
        r[104..120].copy_from_slice(b"ScanSnap iX500  ");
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
    fn model_names_keep_only_printable_ascii() {
        // a device could put terminal escapes, line breaks or other text into the name
        let mut r = reply();
        r[104..120].copy_from_slice(b"Sc\x1b[2J\nSnap\xe2\x80\xae X");
        let want = "Sc?[2J?Snap??? X";
        assert_eq!(parse_probe_reply(&r).unwrap().model, want);
        assert_eq!(
            parse_discovery_reply(&r).unwrap().model.as_deref(),
            Some(want)
        );
    }

    #[test]
    fn rejects_short_or_bad_magic() {
        assert!(parse_probe_reply(&reply()[..119]).is_none());
        let mut r = reply();
        r[0] = b'x';
        assert!(parse_probe_reply(&r).is_none());
    }

    #[test]
    fn discovery_reads_the_ssnr_reply() {
        let d = parse_discovery_reply(&reply()).unwrap();
        assert_eq!(d.dialect(), Some(Dialect::Ssnr));
        assert_eq!(d.format, ReplyFormat::Ssnr);
        assert_eq!(d.model.as_deref(), Some("ScanSnap iX1600"));
        assert_eq!((d.scan_port, d.control_port), (Some(53218), Some(53219)));
        assert_eq!((d.interface_version, d.password), (None, None));
        assert_eq!(d.raw, reply());
        assert!(d.supported());
    }

    #[test]
    fn discovery_reads_the_newer_vens_reply() {
        let d = parse_discovery_reply(&vens144(true)).unwrap();
        assert_eq!(d.dialect(), Some(Dialect::Vens));
        assert_eq!(d.format, ReplyFormat::Vens144);
        assert_eq!(d.model.as_deref(), Some("ScanSnap iX1300"));
        assert_eq!((d.scan_port, d.control_port), (Some(53218), Some(53219)));
        assert_eq!(d.password, Some(true));
        assert_eq!(d.interface_version, None);
        assert_eq!(d.known_model(), Some(&crate::model::IX1300));
        assert!(!d.supported(), "a scanner password is not supported yet");
        let d = parse_discovery_reply(&vens144(false)).unwrap();
        assert_eq!(d.password, Some(false));
        assert!(d.supported());
        assert_eq!(d.serial().as_deref(), Some("TEST00000013"));
        // an iX1300 name in an ssNR reply or an ssNR name in a VENS reply is no known model
        let mut r = vens144(false);
        r[104..119].copy_from_slice(b"ScanSnap iX1600");
        assert_eq!(parse_discovery_reply(&r).unwrap().known_model(), None);
        let mut r = reply();
        r[104..119].copy_from_slice(b"ScanSnap iX1300");
        assert_eq!(parse_discovery_reply(&r).unwrap().known_model(), None);
    }

    #[test]
    fn discovery_reads_the_older_vens_reply() {
        let d = parse_discovery_reply(&vens132()).unwrap();
        assert_eq!(d.format, ReplyFormat::Vens132);
        assert_eq!(d.model.as_deref(), Some("ScanSnap iX500"));
        assert_eq!((d.scan_port, d.control_port), (Some(53218), Some(53219)));
        assert_eq!(d.interface_version, Some(6));
        assert_eq!(d.password, None);
        assert_eq!(d.known_model(), Some(&crate::model::IX500));
        assert!(d.supported());
        // the older layout naming an ssNR model, or no ScanSnap, is not one of them
        let mut r = vens132();
        r[104..120].copy_from_slice(b"ScanSnap iX1600 ");
        assert!(!parse_discovery_reply(&r).unwrap().supported());
        let mut r = vens132();
        r[104..120].copy_from_slice(b"iX500           ");
        assert!(!parse_discovery_reply(&r).unwrap().supported());
        // and the newer layout naming an iX500 is not read as the older one
        let mut r = vens144(false);
        r[104..120].copy_from_slice(b"ScanSnap iX500  ");
        assert!(!parse_discovery_reply(&r).unwrap().supported());
    }

    #[test]
    fn discovery_reads_v2ss_like_the_others() {
        let mut r = reply();
        r[0..4].copy_from_slice(b"V2ss");
        r[104..119].copy_from_slice(b"ScanSnap iX2500");
        let d = parse_discovery_reply(&r).unwrap();
        assert_eq!(d.dialect(), Some(Dialect::V2ss));
        assert_eq!(d.format, ReplyFormat::V2ss);
        assert_eq!(d.model.as_deref(), Some("ScanSnap iX2500"));
        assert_eq!(d.scan_port, Some(53218));
        assert!(!d.supported());
    }

    #[test]
    fn unknown_replies_are_kept_with_their_tag() {
        let mut r = vec![0u8; 40];
        r[0..4].copy_from_slice(b"XyZ\x01");
        let d = parse_discovery_reply(&r).unwrap();
        assert_eq!(d.format, ReplyFormat::Unknown);
        assert_eq!(d.dialect(), None);
        assert_eq!(&d.tag, b"XyZ\x01");
        assert_eq!(d.tag_text(), "XyZ.");
        assert_eq!((d.model.clone(), d.scan_port), (None, None));
        assert_eq!(d.raw.len(), 40);
        // a known tag that fits no layout (e.g. a short ssNR datagram) is unknown too
        let d = parse_discovery_reply(&reply()[..18]).unwrap();
        assert_eq!(d.format, ReplyFormat::Unknown);
        assert_eq!(d.dialect(), Some(Dialect::Ssnr));
        assert!(!d.supported());
        assert!(parse_discovery_reply(b"ssN").is_none());
    }

    #[test]
    fn heartbeat_probe_of_the_ix1500() {
        let p = probe_with(
            Ipv4Addr::new(192, 0, 2, 7),
            [1, 2, 3, 4, 5, 6],
            1,
            55264,
            0x1000,
        );
        let mut want = probe(Ipv4Addr::new(192, 0, 2, 7), [1, 2, 3, 4, 5, 6], 1);
        want[22..26].copy_from_slice(&[0xd7, 0xe0, 0x10, 0x00]);
        assert_eq!(p, want);
    }

    #[test]
    fn the_ix1500_reply_is_supported_with_its_model() {
        // scansnack docs/protocol-ix1500.md: 144 bytes, model `ScanSnap iX1500 ` at 104
        let mut r = reply();
        r[104..120].copy_from_slice(b"ScanSnap iX1500 ");
        r[40..57].copy_from_slice(b"iX1500-TEST000000");
        let d = parse_discovery_reply(&r).unwrap();
        assert_eq!(d.model.as_deref(), Some("ScanSnap iX1500"));
        assert_eq!(d.known_model(), Some(&crate::model::IX1500));
        assert!(d.supported());
        assert_eq!(
            parse_discovery_reply(&reply()).unwrap().known_model(),
            Some(&crate::model::IX1600)
        );
    }

    #[test]
    fn an_unknown_ssnr_model_is_not_supported_yet() {
        let mut r = reply();
        r[104..120].copy_from_slice(b"ScanSnap iX2400\0");
        let d = parse_discovery_reply(&r).unwrap();
        assert_eq!(d.known_model(), None);
        assert!(!d.supported());
        // the INQUIRY-like spelling without "ScanSnap" is not a discovery product name
        let mut r = reply();
        r[104..120].copy_from_slice(b"Fake iX1600\0\0\0\0\0");
        assert!(!parse_discovery_reply(&r).unwrap().supported());
    }

    #[test]
    fn the_164_byte_ix2500_reply_is_supported_with_its_fields() {
        // snapctl docs/protocol.md section 2.2, with made-up values
        let r = crate::ix2500::discovery_reply("TEST000002", [2, 0, 0, 0, 0, 2], Some([0xAB; 16]));
        assert_eq!(r.len(), 164);
        let d = parse_discovery_reply(&r).unwrap();
        assert_eq!(d.format, ReplyFormat::Ssnr);
        assert_eq!(d.model.as_deref(), Some("ScanSnap iX2500"));
        assert_eq!(d.known_model(), Some(&crate::model::IX2500));
        assert!(d.supported());
        assert_eq!(d.serial().as_deref(), Some("TEST000002"));
        assert_eq!(d.occupied(), Some(true));
        assert_eq!(d.panel_host(), Some([0xAB; 16]));
        let free = crate::ix2500::discovery_reply("TEST000002", [2, 0, 0, 0, 0, 2], None);
        let d = parse_discovery_reply(&free).unwrap();
        assert_eq!((d.occupied(), d.panel_host()), (Some(false), Some([0; 16])));
        // the older models' 144 bytes end before the occupancy and the panel's choice
        let old = parse_discovery_reply(&reply()).unwrap();
        assert_eq!((old.occupied(), old.panel_host()), (None, None));
    }

    #[test]
    fn an_ssnr_reply_naming_no_scansnap_is_not_supported() {
        let mut r = reply();
        r[104..120].fill(0);
        let d = parse_discovery_reply(&r).unwrap();
        assert_eq!(d.model, None);
        assert!(!d.supported());
    }

    #[test]
    fn ports_that_do_not_fit_are_none() {
        let mut r = vens144(false);
        r[20..24].copy_from_slice(&0x0001_0000u32.to_be_bytes());
        assert_eq!(parse_discovery_reply(&r).unwrap().scan_port, None);
    }

    #[test]
    fn the_usable_reply_wins() {
        let ssnr = parse_discovery_reply(&reply()).unwrap();
        let vens = parse_discovery_reply(&vens144(false)).unwrap();
        let old = parse_discovery_reply(&vens132()).unwrap();
        let unknown = parse_discovery_reply(b"XXXX").unwrap();
        assert!(ssnr.better_than(&vens) && !vens.better_than(&ssnr));
        // both VENS layouts are supported (the newer one without a password): by layout
        assert!(vens.better_than(&old) && old.better_than(&unknown));
        let locked = parse_discovery_reply(&vens144(true)).unwrap();
        assert!(
            old.better_than(&locked),
            "an iX1300 with a password is not supported yet"
        );
        assert!(locked.better_than(&unknown));
        assert!(!ssnr.better_than(&ssnr));
    }
}
