//! Minimal reader and writer for pcap and pcapng files.
//!
//! Reads every packet with its link type and time. Writing keeps the file format, the packets,
//! their times and the interfaces' link type, snap length and time resolution; everything else
//! (comments, interface names and addresses, name resolution and other blocks) is left out.

/// Ethernet.
pub const LINK_ETHERNET: u32 = 1;
/// Raw IP (no link-layer header).
pub const LINK_RAW: u32 = 101;
/// Raw IPv4.
pub const LINK_IPV4: u32 = 228;
/// Linux cooked capture v1 (`tcpdump -i any`).
pub const LINK_SLL: u32 = 113;
/// Linux cooked capture v2.
pub const LINK_SLL2: u32 = 276;

/// One captured packet.
#[derive(Debug, Clone)]
pub struct Packet {
    /// Link type of the packet's interface.
    pub link: u32,
    /// Capture time in microseconds.
    pub ts_us: u64,
    /// The captured bytes, starting with the link-layer header.
    pub data: Vec<u8>,
    /// Length of the packet on the wire (may be more than was captured).
    pub orig_len: u32,
    /// Time as stored: pcap seconds and fraction, or pcapng high and low word.
    raw_ts: (u32, u32),
    /// pcapng: index into [`Format::Pcapng`]'s interfaces.
    iface: usize,
}

/// A pcapng interface, reduced to what is needed to read the packets.
#[derive(Debug, Clone)]
pub struct Interface {
    link: u32,
    snaplen: u32,
    tsresol: Option<u8>,
    tsoffset: Option<i64>,
}

/// File format of a capture.
#[derive(Debug, Clone)]
pub enum Format {
    /// Classic pcap.
    Pcap {
        /// Fractions are nanoseconds instead of microseconds.
        nanos: bool,
        link: u32,
        snaplen: u32,
    },
    /// pcapng; interfaces of all sections in file order.
    Pcapng { interfaces: Vec<Interface> },
}

/// A capture file in memory.
#[derive(Debug, Clone)]
pub struct Capture {
    pub format: Format,
    pub packets: Vec<Packet>,
    /// pcapng: options and blocks that a rewrite leaves out (comments, names, statistics, ...).
    pub dropped_metadata: usize,
}

fn u16_at(d: &[u8], o: usize, le: bool) -> Option<u16> {
    let b: [u8; 2] = d.get(o..o + 2)?.try_into().ok()?;
    Some(if le {
        u16::from_le_bytes(b)
    } else {
        u16::from_be_bytes(b)
    })
}

fn u32_at(d: &[u8], o: usize, le: bool) -> Option<u32> {
    let b: [u8; 4] = d.get(o..o + 4)?.try_into().ok()?;
    Some(if le {
        u32::from_le_bytes(b)
    } else {
        u32::from_be_bytes(b)
    })
}

/// Reads a pcap or pcapng file from its bytes.
pub fn parse(data: &[u8]) -> Result<Capture, String> {
    match data.get(..4) {
        Some([0x0a, 0x0d, 0x0d, 0x0a]) => parse_pcapng(data),
        Some(m) if pcap_magic(m).is_some() => parse_pcap(data),
        _ => Err("not a pcap or pcapng file".into()),
    }
}

/// Little endian and nanoseconds for a pcap magic.
fn pcap_magic(m: &[u8]) -> Option<(bool, bool)> {
    match m {
        [0xd4, 0xc3, 0xb2, 0xa1] => Some((true, false)),
        [0xa1, 0xb2, 0xc3, 0xd4] => Some((false, false)),
        [0x4d, 0x3c, 0xb2, 0xa1] => Some((true, true)),
        [0xa1, 0xb2, 0x3c, 0x4d] => Some((false, true)),
        _ => None,
    }
}

fn parse_pcap(data: &[u8]) -> Result<Capture, String> {
    let (le, nanos) = pcap_magic(&data[..4]).ok_or("not a pcap file")?;
    let short = || "pcap file header cut short".to_string();
    let snaplen = u32_at(data, 16, le).ok_or_else(short)?;
    let link = u32_at(data, 20, le).ok_or_else(short)? & 0xffff;
    let mut packets = Vec::new();
    let mut pos = 24;
    while pos + 16 <= data.len() {
        let field = |o| u32_at(data, pos + o, le).unwrap_or(0);
        let (sec, frac, cap, orig) = (field(0), field(4), field(8) as usize, field(12));
        let Some(bytes) = data.get(pos + 16..pos + 16 + cap) else {
            break; // cut-off last record
        };
        let us = u64::from(sec) * 1_000_000 + u64::from(if nanos { frac / 1000 } else { frac });
        packets.push(Packet {
            link,
            ts_us: us,
            data: bytes.to_vec(),
            orig_len: orig,
            raw_ts: (sec, frac),
            iface: 0,
        });
        pos += 16 + cap;
    }
    Ok(Capture {
        format: Format::Pcap {
            nanos,
            link,
            snaplen,
        },
        packets,
        dropped_metadata: 0,
    })
}

/// Options of a pcapng block body from `start`: (code, value) pairs.
fn options(body: &[u8], start: usize, le: bool) -> Vec<(u16, &[u8])> {
    let mut out = Vec::new();
    let mut pos = start;
    while let (Some(code), Some(len)) = (u16_at(body, pos, le), u16_at(body, pos + 2, le)) {
        if code == 0 {
            break;
        }
        let Some(value) = body.get(pos + 4..pos + 4 + usize::from(len)) else {
            break;
        };
        out.push((code, value));
        pos += 4 + usize::from(len).div_ceil(4) * 4;
    }
    out
}

/// Converts a pcapng time stamp to microseconds.
fn to_us(ts: u64, iface: &Interface) -> u64 {
    let r = iface.tsresol.unwrap_or(6);
    let us = if r & 0x80 != 0 {
        ((u128::from(ts) * 1_000_000) >> (r & 0x7f).min(127)) as u64
    } else if r >= 6 {
        ts / 10u64.saturating_pow(u32::from(r - 6))
    } else {
        ts.saturating_mul(10u64.pow(u32::from(6 - r)))
    };
    let offset = iface.tsoffset.unwrap_or(0).saturating_mul(1_000_000);
    us.saturating_add_signed(offset)
}

fn parse_pcapng(data: &[u8]) -> Result<Capture, String> {
    let mut le = true;
    let mut interfaces: Vec<Interface> = Vec::new();
    let mut section_base = 0;
    let mut packets = Vec::new();
    let mut dropped = 0;
    let mut pos = 0;
    while pos + 12 <= data.len() {
        if data[pos..pos + 4] == [0x0a, 0x0d, 0x0d, 0x0a] {
            le = data.get(pos + 8..pos + 12) == Some(&[0x4d, 0x3c, 0x2b, 0x1a]);
            section_base = interfaces.len();
        }
        let btype = u32_at(data, pos, le).unwrap_or(0);
        let blen = u32_at(data, pos + 4, le).unwrap_or(0) as usize;
        if blen < 12 || pos + blen > data.len() {
            break;
        }
        let body = &data[pos + 8..pos + blen - 4];
        match btype {
            0x0a0d_0d0a => dropped += options(body, 16, le).len(),
            1 => {
                let opts = options(body, 8, le);
                let mut iface = Interface {
                    link: u32::from(u16_at(body, 0, le).unwrap_or(0)),
                    snaplen: u32_at(body, 4, le).unwrap_or(0),
                    tsresol: None,
                    tsoffset: None,
                };
                for (code, value) in &opts {
                    match (code, value.len()) {
                        (9, 1) => iface.tsresol = Some(value[0]),
                        (14, 8) => {
                            let b: [u8; 8] = (*value).try_into().unwrap_or([0; 8]);
                            iface.tsoffset = Some(if le {
                                i64::from_le_bytes(b)
                            } else {
                                i64::from_be_bytes(b)
                            });
                        }
                        _ => dropped += 1,
                    }
                }
                interfaces.push(iface);
            }
            6 => {
                let f = |o| u32_at(body, o, le).unwrap_or(0);
                let (id, hi, lo, cap, orig) = (f(0) as usize, f(4), f(8), f(12) as usize, f(16));
                let idx = section_base + id;
                let (Some(iface), Some(bytes)) = (interfaces.get(idx), body.get(20..20 + cap))
                else {
                    dropped += 1;
                    pos += blen;
                    continue;
                };
                dropped += options(body, 20 + cap.div_ceil(4) * 4, le).len();
                packets.push(Packet {
                    link: iface.link,
                    ts_us: to_us((u64::from(hi) << 32) | u64::from(lo), iface),
                    data: bytes.to_vec(),
                    orig_len: orig,
                    raw_ts: (hi, lo),
                    iface: idx,
                });
            }
            3 => {
                // Simple packet block: no time, interface 0 of the section.
                let orig = u32_at(body, 0, le);
                match (interfaces.get(section_base), orig) {
                    (Some(iface), Some(orig)) => {
                        let cap = (orig as usize).min(body.len().saturating_sub(4));
                        let cap = match iface.snaplen {
                            0 => cap,
                            s => cap.min(s as usize),
                        };
                        packets.push(Packet {
                            link: iface.link,
                            ts_us: 0,
                            data: body[4..4 + cap].to_vec(),
                            orig_len: orig,
                            raw_ts: (0, 0),
                            iface: section_base,
                        });
                    }
                    // no interface, or a block too short for its length field
                    _ => dropped += 1,
                }
            }
            _ => dropped += 1,
        }
        pos += blen;
    }
    Ok(Capture {
        format: Format::Pcapng { interfaces },
        packets,
        dropped_metadata: dropped,
    })
}

fn block(out: &mut Vec<u8>, btype: u32, mut body: Vec<u8>) {
    body.resize(body.len().div_ceil(4) * 4, 0);
    let len = u32::try_from(12 + body.len()).expect("block too large");
    out.extend_from_slice(&btype.to_le_bytes());
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(&body);
    out.extend_from_slice(&len.to_le_bytes());
}

fn option(body: &mut Vec<u8>, code: u16, value: &[u8]) {
    body.extend_from_slice(&code.to_le_bytes());
    body.extend_from_slice(&(value.len() as u16).to_le_bytes());
    body.extend_from_slice(value);
    body.resize(body.len().div_ceil(4) * 4, 0);
}

impl Capture {
    /// The capture as file bytes, in its own format (little endian), with only the given packets.
    pub fn to_bytes(&self, keep: impl Fn(usize) -> bool) -> Vec<u8> {
        let mut out = Vec::new();
        let packets = self.packets.iter().enumerate().filter(|(i, _)| keep(*i));
        match &self.format {
            Format::Pcap {
                nanos,
                link,
                snaplen,
            } => {
                let magic: u32 = if *nanos { 0xa1b2_3c4d } else { 0xa1b2_c3d4 };
                out.extend_from_slice(&magic.to_le_bytes());
                out.extend_from_slice(&2u16.to_le_bytes());
                out.extend_from_slice(&4u16.to_le_bytes());
                out.extend_from_slice(&[0; 8]);
                out.extend_from_slice(&snaplen.to_le_bytes());
                out.extend_from_slice(&link.to_le_bytes());
                for (_, p) in packets {
                    out.extend_from_slice(&p.raw_ts.0.to_le_bytes());
                    out.extend_from_slice(&p.raw_ts.1.to_le_bytes());
                    out.extend_from_slice(&(p.data.len() as u32).to_le_bytes());
                    out.extend_from_slice(&p.orig_len.to_le_bytes());
                    out.extend_from_slice(&p.data);
                }
            }
            Format::Pcapng { interfaces } => {
                let mut shb = Vec::new();
                shb.extend_from_slice(&0x1a2b_3c4du32.to_le_bytes());
                shb.extend_from_slice(&1u16.to_le_bytes());
                shb.extend_from_slice(&0u16.to_le_bytes());
                shb.extend_from_slice(&(-1i64).to_le_bytes());
                block(&mut out, 0x0a0d_0d0a, shb);
                for i in interfaces {
                    let mut idb = Vec::new();
                    idb.extend_from_slice(&(i.link as u16).to_le_bytes());
                    idb.extend_from_slice(&[0; 2]);
                    idb.extend_from_slice(&i.snaplen.to_le_bytes());
                    if let Some(r) = i.tsresol {
                        option(&mut idb, 9, &[r]);
                    }
                    if let Some(o) = i.tsoffset {
                        option(&mut idb, 14, &o.to_le_bytes());
                    }
                    if i.tsresol.is_some() || i.tsoffset.is_some() {
                        idb.extend_from_slice(&[0; 4]);
                    }
                    block(&mut out, 1, idb);
                }
                for (_, p) in packets {
                    let mut epb = Vec::with_capacity(20 + p.data.len() + 3);
                    epb.extend_from_slice(&(p.iface as u32).to_le_bytes());
                    epb.extend_from_slice(&p.raw_ts.0.to_le_bytes());
                    epb.extend_from_slice(&p.raw_ts.1.to_le_bytes());
                    epb.extend_from_slice(&(p.data.len() as u32).to_le_bytes());
                    epb.extend_from_slice(&p.orig_len.to_le_bytes());
                    epb.extend_from_slice(&p.data);
                    block(&mut out, 6, epb);
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::testcap::{HOST, SCANNER, ether, ipv4, pcap, pcapng, udp};

    fn probe() -> Vec<u8> {
        ether(&ipv4(HOST, SCANNER, 17, &udp(55264, 52217, b"ssNR"), 1))
    }

    #[test]
    fn reads_every_packet() {
        let c = parse(&pcapng(&[probe(), probe(), probe()])).unwrap();
        assert_eq!(c.packets.len(), 3);
        assert_eq!(c.packets[0].link, LINK_ETHERNET);
        assert_eq!(c.packets[2].ts_us, 2000);
        assert_eq!(c.packets[1].data, probe());
    }

    #[test]
    fn reads_classic_pcap_in_both_byte_orders() {
        let le = parse(&pcap(&[probe(), probe()])).unwrap();
        assert_eq!(le.packets.len(), 2);
        assert_eq!(le.packets[1].ts_us, 1_000_001);
        let mut be = Vec::new();
        be.extend_from_slice(&[0xa1, 0xb2, 0xc3, 0xd4, 0, 2, 0, 4]);
        be.extend_from_slice(&[0; 8]);
        be.extend_from_slice(&65535u32.to_be_bytes());
        be.extend_from_slice(&1u32.to_be_bytes());
        let p = probe();
        for v in [3u32, 7, p.len() as u32, p.len() as u32] {
            be.extend_from_slice(&v.to_be_bytes());
        }
        be.extend_from_slice(&p);
        let c = parse(&be).unwrap();
        assert_eq!(c.packets[0].ts_us, 3_000_007);
        assert_eq!(c.packets[0].data, p);
    }

    #[test]
    fn nanosecond_resolution_is_converted() {
        let mut file = Vec::new();
        block(&mut file, 0x0a0d_0d0a, {
            let mut b = 0x1a2b_3c4du32.to_le_bytes().to_vec();
            b.extend_from_slice(&[1, 0, 0, 0]);
            b.extend_from_slice(&(-1i64).to_le_bytes());
            b
        });
        let mut idb = vec![1, 0, 0, 0, 0, 0, 0, 0];
        option(&mut idb, 9, &[9]);
        option(&mut idb, 2, b"secret interface name");
        idb.extend_from_slice(&[0; 4]);
        block(&mut file, 1, idb);
        let p = probe();
        let mut epb = vec![0; 4];
        let ns: u64 = 5_000_000_123;
        epb.extend_from_slice(&((ns >> 32) as u32).to_le_bytes());
        epb.extend_from_slice(&(ns as u32).to_le_bytes());
        epb.extend_from_slice(&(p.len() as u32).to_le_bytes());
        epb.extend_from_slice(&(p.len() as u32).to_le_bytes());
        epb.extend_from_slice(&p);
        block(&mut file, 6, epb);
        block(&mut file, 4, vec![1, 0, 4, 0, 192, 0, 2, 1]);
        let c = parse(&file).unwrap();
        assert_eq!(c.packets[0].ts_us, 5_000_000);
        assert_eq!(
            c.dropped_metadata, 2,
            "interface name and name resolution block"
        );
        let again = parse(&c.to_bytes(|_| true)).unwrap();
        assert_eq!(again.packets[0].ts_us, 5_000_000);
        assert_eq!(again.dropped_metadata, 0);
    }

    #[test]
    fn rewrite_keeps_packets_and_times() {
        for file in [pcapng(&[probe(), probe()]), pcap(&[probe(), probe()])] {
            let c = parse(&file).unwrap();
            let out = parse(&c.to_bytes(|i| i == 1)).unwrap();
            assert_eq!(out.packets.len(), 1);
            assert_eq!(out.packets[0].ts_us, c.packets[1].ts_us);
            assert_eq!(out.packets[0].data, c.packets[1].data);
        }
    }

    #[test]
    fn simple_packet_block_without_body_is_skipped() {
        // an interface, then a simple packet block of only 12 bytes (no room for its length field)
        let mut file = Vec::new();
        block(&mut file, 0x0a0d_0d0a, {
            let mut b = 0x1a2b_3c4du32.to_le_bytes().to_vec();
            b.extend_from_slice(&[1, 0, 0, 0]);
            b.extend_from_slice(&(-1i64).to_le_bytes());
            b
        });
        block(&mut file, 1, vec![1, 0, 0, 0, 0, 0, 0, 0]);
        block(&mut file, 3, Vec::new());
        let c = parse(&file).unwrap();
        assert!(c.packets.is_empty());
        assert_eq!(c.dropped_metadata, 1);
    }

    #[test]
    fn rejects_other_files() {
        assert!(parse(b"GIF89a....").is_err());
        assert!(parse(&[]).is_err());
    }
}
