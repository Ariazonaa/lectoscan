//! IPv4, TCP and UDP inside captured packets, and TCP streams to and from the scanner.
//!
//! Capture tools can log the same packet several times (pktmon logs it at several components);
//! duplicates are dropped when streams and datagram lists are built.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;

use lectoscan_proto::frame::DIALECT_MAGICS;

use super::pcap::{LINK_ETHERNET, LINK_IPV4, LINK_RAW, LINK_SLL, LINK_SLL2, Packet};

/// Discovery and keep-alive (UDP).
pub const DISCOVERY_PORT: u16 = 52217;
/// Scan channel (TCP).
pub const SCAN_PORT: u16 = 53218;
/// Control channel (TCP).
pub const CONTROL_PORT: u16 = 53219;

pub const PROTO_TCP: u8 = 6;
pub const PROTO_UDP: u8 = 17;

/// Where the parts of an IPv4 packet are, as offsets into the packet bytes.
#[derive(Debug, Clone)]
pub struct Ipv4 {
    /// Start of the IP header.
    pub ip: usize,
    /// End of the IP header.
    pub header_end: usize,
    /// End of the IP packet, limited to what was captured.
    pub end: usize,
    /// The IP total length points past the captured bytes.
    pub truncated: bool,
    pub proto: u8,
    pub src: [u8; 4],
    pub dst: [u8; 4],
    pub ident: [u8; 2],
    /// Part of a fragmented packet.
    pub fragment: bool,
}

/// A TCP or UDP header inside an [`Ipv4`] packet.
#[derive(Debug, Clone)]
pub struct Transport {
    pub sport: u16,
    pub dport: u16,
    /// Payload bytes in the packet.
    pub payload: Range<usize>,
    /// TCP sequence number (0 for UDP).
    pub seq: u32,
    /// TCP flags (0 for UDP).
    pub flags: u8,
}

/// Offset of the IP header for the link type, if the packet carries IPv4.
fn ip_start(link: u32, d: &[u8]) -> Option<usize> {
    let (mut ethertype_at, mut start) = match link {
        LINK_ETHERNET => (12, 14),
        LINK_SLL => (14, 16),
        LINK_SLL2 => (0, 20),
        LINK_RAW | LINK_IPV4 => return (d.first()? >> 4 == 4).then_some(0),
        _ => return None,
    };
    // 802.1Q VLAN tags
    while link == LINK_ETHERNET && d.get(ethertype_at..ethertype_at + 2)? == [0x81, 0x00] {
        ethertype_at += 4;
        start += 4;
    }
    (d.get(ethertype_at..ethertype_at + 2)? == [0x08, 0x00]).then_some(start)
}

/// Byte ranges of the link-layer addresses (Ethernet source and destination, SLL address).
pub fn link_addresses(link: u32, d: &[u8]) -> Vec<Range<usize>> {
    let fits = |r: Range<usize>| (r.end <= d.len()).then_some(r);
    match link {
        LINK_ETHERNET => [fits(0..6), fits(6..12)].into_iter().flatten().collect(),
        LINK_SLL => fits(6..12).into_iter().collect(),
        LINK_SLL2 => fits(12..18).into_iter().collect(),
        _ => Vec::new(),
    }
}

/// Parses the IPv4 header of a packet.
pub fn ipv4(p: &Packet) -> Option<Ipv4> {
    ipv4_in(p.link, &p.data)
}

/// Parses the IPv4 header in packet bytes of the given link type.
pub fn ipv4_in(link: u32, d: &[u8]) -> Option<Ipv4> {
    let ip = ip_start(link, d)?;
    let h = d.get(ip..ip + 20)?;
    if h[0] >> 4 != 4 {
        return None;
    }
    let ihl = usize::from(h[0] & 15) * 4;
    let total = usize::from(u16::from_be_bytes([h[2], h[3]]));
    if ihl < 20 || total < ihl || ip + ihl > d.len() {
        return None;
    }
    let flags_frag = u16::from_be_bytes([h[6], h[7]]);
    Some(Ipv4 {
        ip,
        header_end: ip + ihl,
        end: (ip + total).min(d.len()),
        truncated: ip + total > d.len(),
        proto: h[9],
        src: h[12..16].try_into().ok()?,
        dst: h[16..20].try_into().ok()?,
        ident: [h[4], h[5]],
        fragment: flags_frag & 0x3fff != 0,
    })
}

/// Parses the TCP or UDP header of an unfragmented packet.
pub fn transport(p: &Packet, ip: &Ipv4) -> Option<Transport> {
    if ip.fragment {
        return None;
    }
    let d = &p.data[..ip.end];
    let s = ip.header_end;
    let port = |o: usize| {
        Some(u16::from_be_bytes(
            d.get(s + o..s + o + 2)?.try_into().ok()?,
        ))
    };
    match ip.proto {
        PROTO_TCP => {
            let off = usize::from(*d.get(s + 12)? >> 4) * 4;
            if off < 20 || s + off > d.len() {
                return None;
            }
            Some(Transport {
                sport: port(0)?,
                dport: port(2)?,
                payload: s + off..d.len(),
                seq: u32::from_be_bytes(d.get(s + 4..s + 8)?.try_into().ok()?),
                flags: *d.get(s + 13)?,
            })
        }
        PROTO_UDP => (s + 8 <= d.len()).then(|| Transport {
            sport: port(0).unwrap_or(0),
            dport: port(2).unwrap_or(0),
            payload: s + 8..d.len(),
            seq: 0,
            flags: 0,
        }),
        _ => None,
    }
}

/// Whether a payload starts with a ScanSnap dialect magic.
pub fn has_magic(payload: &[u8]) -> bool {
    payload
        .get(..4)
        .is_some_and(|m| DIALECT_MAGICS.iter().any(|d| d == m))
}

fn is_broadcast(a: [u8; 4]) -> bool {
    a == [255; 4] || a[3] == 255 || a[0] >= 224 || a == [0; 4]
}

/// Scanner addresses seen in the capture, in order of appearance: the side of TCP connections on
/// the scan or control port, and the sender of discovery replies.
pub fn find_scanners(pkts: &[Packet]) -> Vec<[u8; 4]> {
    let mut out: Vec<[u8; 4]> = Vec::new();
    for p in pkts {
        let Some(ip) = ipv4(p) else { continue };
        let Some(t) = transport(p, &ip) else { continue };
        let found = match ip.proto {
            PROTO_TCP if [SCAN_PORT, CONTROL_PORT].contains(&t.sport) => Some(ip.src),
            PROTO_TCP if [SCAN_PORT, CONTROL_PORT].contains(&t.dport) => Some(ip.dst),
            PROTO_UDP
                if t.sport == DISCOVERY_PORT
                    && t.dport != DISCOVERY_PORT
                    && has_magic(&p.data[t.payload.clone()]) =>
            {
                Some(ip.src)
            }
            _ => None,
        };
        if let Some(a) = found.filter(|a| !is_broadcast(*a) && !out.contains(a)) {
            out.push(a);
        }
    }
    out
}

/// The scanners found by their ports plus `extra`; an error when there is none.
pub fn scanners(pkts: &[Packet], extra: &[[u8; 4]]) -> Result<Vec<[u8; 4]>, String> {
    let mut found = find_scanners(pkts);
    for s in extra {
        if !found.contains(s) {
            found.push(*s);
        }
    }
    if found.is_empty() {
        return Err(
            "no scanner traffic found (ports 52217, 53218, 53219); give the scanner's address with --scanner"
                .into(),
        );
    }
    Ok(found)
}

/// Direction relative to the scanner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Dir {
    ToScanner,
    FromScanner,
}

impl Dir {
    fn index(self) -> usize {
        match self {
            Dir::ToScanner => 0,
            Dir::FromScanner => 1,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Dir::ToScanner => "to_scanner",
            Dir::FromScanner => "from_scanner",
        }
    }
}

/// A UDP datagram to or from a scanner.
#[derive(Debug, Clone)]
pub struct Datagram {
    pub ts: u64,
    pub dir: Dir,
    pub sport: u16,
    pub dport: u16,
    pub payload: Vec<u8>,
}

/// UDP datagrams to and from the scanners, without duplicates.
pub fn udp_datagrams(pkts: &[Packet], scanners: &[[u8; 4]]) -> Vec<Datagram> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for p in pkts {
        let Some(ip) = ipv4(p).filter(|ip| ip.proto == PROTO_UDP) else {
            continue;
        };
        let dir = if scanners.contains(&ip.src) {
            Dir::FromScanner
        } else if scanners.contains(&ip.dst) {
            Dir::ToScanner
        } else {
            continue;
        };
        let seg = p.data[ip.header_end..ip.end].to_vec();
        if !seen.insert((dir, ip.ident, seg)) {
            continue;
        }
        let Some(t) = transport(p, &ip) else { continue };
        out.push(Datagram {
            ts: p.ts_us,
            dir,
            sport: t.sport,
            dport: t.dport,
            payload: p.data[t.payload].to_vec(),
        });
    }
    out
}

/// Where one packet's TCP payload lies in its reassembled stream.
#[derive(Debug, Clone)]
pub struct Placement {
    /// Index of the packet.
    pub pkt: usize,
    /// Payload bytes in the packet.
    pub range: Range<usize>,
    /// Offset in the stream; `None` for bytes before the stream's start (old retransmissions).
    pub offset: Option<usize>,
}

/// One TCP connection between a host and a scanner.
#[derive(Debug, Clone, Default)]
pub struct Stream {
    pub scanner_port: u16,
    pub start: u64,
    pub to_scanner: Vec<u8>,
    pub from_scanner: Vec<u8>,
    /// (offset in `to_scanner`, time) for each new chunk.
    pub marks_to: Vec<(usize, u64)>,
    /// (offset in `from_scanner`, time) for each new chunk.
    pub marks_from: Vec<(usize, u64)>,
    /// Where each packet's payload went, per direction (to, from).
    pub placed: [Vec<Placement>; 2],
}

impl Stream {
    pub fn bytes_mut(&mut self, dir: Dir) -> &mut Vec<u8> {
        match dir {
            Dir::ToScanner => &mut self.to_scanner,
            Dir::FromScanner => &mut self.from_scanner,
        }
    }

    pub fn placements(&self, dir: Dir) -> &[Placement] {
        &self.placed[dir.index()]
    }
}

/// Longest payload per distance from the first payload seen: (time, packet, payload range).
type Segments = BTreeMap<i64, (u64, usize, Range<usize>)>;

#[derive(Default)]
struct Conn {
    start: u64,
    end: u64,
    isn: Option<u32>,
    /// Sequence number right after the SYN, per direction.
    base: [Option<u32>; 2],
    /// Sequence number of the first payload seen, per direction.
    refs: [Option<u32>; 2],
    /// Longest payload per distance from `refs`: (time, packet, payload range).
    segs: [Segments; 2],
    /// Every payload: (packet, payload range, distance from `refs`).
    all: [Vec<(usize, Range<usize>, i64)>; 2],
}

/// Signed distance from `reference` to `seq`, so a wrap past 2^32 keeps the order.
fn distance(seq: u32, reference: u32) -> i64 {
    i64::from(seq.wrapping_sub(reference) as i32)
}

/// One stream per TCP connection with a scanner, in order of first packet.
///
/// Sequence numbers are taken relative to each direction's first byte, so a connection that
/// crosses 2^32 stays in order. A new SYN from the host on a port pair that was used before
/// (different initial sequence number) starts a new connection instead of being glued on.
pub fn tcp_streams(pkts: &[Packet], scanners: &[[u8; 4]]) -> Vec<Stream> {
    type Key = ([u8; 4], u16, [u8; 4], u16);
    let mut order: Vec<Key> = Vec::new();
    let mut conns: HashMap<Key, Vec<Conn>> = HashMap::new();
    for (i, p) in pkts.iter().enumerate() {
        let Some(ip) = ipv4(p).filter(|ip| ip.proto == PROTO_TCP) else {
            continue;
        };
        let Some(t) = transport(p, &ip) else { continue };
        let (dir, key) = if scanners.contains(&ip.src) {
            (Dir::FromScanner, (ip.dst, t.dport, ip.src, t.sport))
        } else if scanners.contains(&ip.dst) {
            (Dir::ToScanner, (ip.src, t.sport, ip.dst, t.dport))
        } else {
            continue;
        };
        let lst = conns.entry(key).or_insert_with(|| {
            order.push(key);
            Vec::new()
        });
        let syn = t.flags & 0x02 != 0;
        let new_conn =
            syn && dir == Dir::ToScanner && lst.last().is_some_and(|c| c.isn != Some(t.seq));
        if lst.is_empty() || new_conn {
            lst.push(Conn {
                start: p.ts_us,
                end: p.ts_us,
                ..Conn::default()
            });
        }
        let c = lst.last_mut().expect("just pushed");
        c.end = c.end.max(p.ts_us);
        c.start = c.start.min(p.ts_us);
        let d = dir.index();
        if syn {
            if dir == Dir::ToScanner && c.isn.is_none() {
                c.isn = Some(t.seq);
            }
            // data of this direction starts right after the SYN
            c.base[d].get_or_insert(t.seq.wrapping_add(1));
        }
        if !t.payload.is_empty() {
            let reference = *c.refs[d].get_or_insert(t.seq);
            let dist = distance(t.seq, reference);
            let len = t.payload.len();
            c.all[d].push((i, t.payload.clone(), dist));
            match c.segs[d].get_mut(&dist) {
                Some(old) if len > old.2.len() => *old = (old.0, i, t.payload.clone()),
                Some(_) => {}
                None => {
                    c.segs[d].insert(dist, (p.ts_us, i, t.payload.clone()));
                }
            }
        }
    }
    let mut streams = Vec::new();
    for key in order {
        for c in conns.remove(&key).unwrap_or_default() {
            let mut s = Stream {
                scanner_port: key.3,
                start: c.start,
                ..Stream::default()
            };
            for dir in [Dir::ToScanner, Dir::FromScanner] {
                let d = dir.index();
                let Some(reference) = c.refs[d] else { continue };
                // the direction's first byte: right after the SYN if one was seen (earlier bytes
                // are old retransmissions), otherwise the lowest segment
                let start = match c.base[d] {
                    Some(syn) => distance(syn, reference),
                    None => *c.segs[d].keys().next().expect("payload seen"),
                };
                let (bytes, marks, first) = assemble(pkts, &c.segs[d], start);
                *s.bytes_mut(dir) = bytes;
                match dir {
                    Dir::ToScanner => s.marks_to = marks,
                    Dir::FromScanner => s.marks_from = marks,
                }
                s.placed[d] = c.all[d]
                    .iter()
                    .map(|(pkt, range, dist)| Placement {
                        pkt: *pkt,
                        range: range.clone(),
                        offset: (*dist >= start).then(|| (dist - start - first) as usize),
                    })
                    .collect();
            }
            streams.push(s);
        }
    }
    streams.sort_by_key(|s| s.start);
    streams
}

/// Zeros filled in for lost data, at most this many times the payload bytes of the direction: a
/// crafted capture with sequence numbers far apart would otherwise take gigabytes.
const MAX_FILL_PER_BYTE: usize = 4;

/// Joins the segments from `start` on. Lost data is filled with zeros so offsets stay honest; the
/// stream ends at a gap larger than the zeros left (see [`MAX_FILL_PER_BYTE`]).
/// Returns the bytes, the chunk marks and the relative position of the first byte.
fn assemble(pkts: &[Packet], segs: &Segments, start: i64) -> (Vec<u8>, Vec<(usize, u64)>, i64) {
    let mut out = Vec::new();
    let mut marks = Vec::new();
    let mut next: Option<i64> = None;
    let mut first = 0;
    let mut fill_left = segs
        .range(start..)
        .map(|(_, (_, _, r))| r.len())
        .sum::<usize>()
        .saturating_mul(MAX_FILL_PER_BYTE);
    for (&dist, (ts, pkt, range)) in segs.range(start..) {
        let seq = dist - start;
        let payload = &pkts[*pkt].data[range.clone()];
        let n = *next.get_or_insert_with(|| {
            first = seq;
            seq
        });
        let n = if seq > n {
            let gap = usize::try_from(seq - n).unwrap_or(usize::MAX);
            if gap > fill_left {
                break;
            }
            fill_left -= gap;
            out.resize(out.len() + gap, 0);
            seq
        } else {
            n
        };
        let skip = (n - seq) as usize;
        if skip < payload.len() {
            marks.push((out.len(), *ts));
            out.extend_from_slice(&payload[skip..]);
            next = Some(seq + payload.len() as i64);
        } else {
            next = Some(n);
        }
    }
    (out, marks, first)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::pcap::parse;
    use crate::capture::testcap::{
        HOST, SCANNER, ether, ipv4 as ip_packet, pcapng, tcp, tcp_flags, udp,
    };

    fn packets(frames: &[Vec<u8>]) -> Vec<Packet> {
        parse(&pcapng(frames)).unwrap().packets
    }

    #[test]
    fn a_huge_sequence_gap_is_not_filled() {
        // two segments 1 GiB apart: filling the gap with zeros would take 1 GiB of memory
        let a = ether(&ip_packet(
            SCANNER,
            HOST,
            6,
            &tcp(53218, 50000, 0, b"abc"),
            1,
        ));
        let b = ether(&ip_packet(
            SCANNER,
            HOST,
            6,
            &tcp(53218, 50000, 0x4000_0000, b"def"),
            2,
        ));
        let pk = packets(&[a, b]);
        let streams = tcp_streams(&pk, &[SCANNER]);
        assert_eq!(
            streams[0].from_scanner, b"abc",
            "the far segment is left out"
        );
    }

    #[test]
    fn a_small_gap_is_filled_with_zeros() {
        let a = ether(&ip_packet(
            SCANNER,
            HOST,
            6,
            &tcp(53218, 50000, 0, b"abcd"),
            1,
        ));
        let b = ether(&ip_packet(
            SCANNER,
            HOST,
            6,
            &tcp(53218, 50000, 8, b"efgh"),
            2,
        ));
        let pk = packets(&[a, b]);
        let streams = tcp_streams(&pk, &[SCANNER]);
        assert_eq!(streams[0].from_scanner, b"abcd\0\0\0\0efgh");
    }

    #[test]
    fn tcp_stream_reassembled_despite_duplicates_and_order() {
        let a = ether(&ip_packet(
            SCANNER,
            HOST,
            6,
            &tcp(53218, 50000, 100, b"hello "),
            7,
        ));
        let b = ether(&ip_packet(
            SCANNER,
            HOST,
            6,
            &tcp(53218, 50000, 106, b"world"),
            8,
        ));
        let c = ether(&ip_packet(
            HOST,
            SCANNER,
            6,
            &tcp(50000, 53218, 5, b"req"),
            9,
        ));
        let pk = packets(&[b.clone(), a.clone(), a, c, b]);
        let streams = tcp_streams(&pk, &[SCANNER]);
        assert_eq!(streams.len(), 1);
        let s = &streams[0];
        assert_eq!(s.scanner_port, 53218);
        assert_eq!(s.from_scanner, b"hello world");
        assert_eq!(s.to_scanner, b"req");
        // every copy of a segment knows its place in the stream
        let offsets: Vec<_> = s
            .placements(Dir::FromScanner)
            .iter()
            .map(|p| p.offset)
            .collect();
        assert_eq!(offsets, vec![Some(6), Some(0), Some(0), Some(6)]);
    }

    #[test]
    fn udp_duplicates_from_several_components_removed() {
        let p = ether(&ip_packet(
            SCANNER,
            HOST,
            17,
            &udp(52217, 55264, &[b"ssNR".as_slice(), &[0; 140]].concat()),
            3,
        ));
        let q = ether(&ip_packet(
            SCANNER,
            HOST,
            17,
            &udp(52217, 55264, &[b"ssNR".as_slice(), &[0; 140]].concat()),
            4,
        ));
        let d = udp_datagrams(&packets(&[p.clone(), p, q]), &[SCANNER]);
        assert_eq!(d.len(), 2);
        assert_eq!(d[0].dir, Dir::FromScanner);
        assert_eq!(d[0].payload.len(), 144);
    }

    #[test]
    fn sequence_numbers_wrapping_past_2_32_stay_in_order() {
        let pk = packets(&[
            ether(&ip_packet(
                HOST,
                SCANNER,
                6,
                &tcp(50000, 53218, 0xFFFF_FFF0, &[b'A'; 16]),
                1,
            )),
            ether(&ip_packet(
                HOST,
                SCANNER,
                6,
                &tcp(50000, 53218, 0, &[b'B'; 8]),
                2,
            )),
        ]);
        let streams = tcp_streams(&pk, &[SCANNER]);
        assert_eq!(streams.len(), 1);
        assert_eq!(
            streams[0].to_scanner,
            [[b'A'; 16].as_slice(), &[b'B'; 8]].concat()
        );
    }

    #[test]
    fn a_reused_port_pair_starts_a_new_connection() {
        let (syn, fin) = (0x02, 0x11);
        let pk = packets(&[
            ether(&ip_packet(
                HOST,
                SCANNER,
                6,
                &tcp_flags(50001, 53219, 100, b"", syn),
                1,
            )),
            ether(&ip_packet(
                HOST,
                SCANNER,
                6,
                &tcp(50001, 53219, 101, b"one"),
                2,
            )),
            ether(&ip_packet(
                HOST,
                SCANNER,
                6,
                &tcp_flags(50001, 53219, 104, b"", fin),
                3,
            )),
            ether(&ip_packet(
                HOST,
                SCANNER,
                6,
                &tcp_flags(50001, 53219, 9000, b"", syn),
                4,
            )),
            ether(&ip_packet(
                HOST,
                SCANNER,
                6,
                &tcp(50001, 53219, 9001, b"two"),
                5,
            )),
        ]);
        let streams = tcp_streams(&pk, &[SCANNER]);
        let got: Vec<_> = streams.iter().map(|s| s.to_scanner.clone()).collect();
        assert_eq!(got, vec![b"one".to_vec(), b"two".to_vec()]);
    }

    #[test]
    fn bytes_before_the_syn_are_not_placed() {
        // a late copy of bytes from before the SYN (logged after it)
        let pk = packets(&[
            ether(&ip_packet(
                HOST,
                SCANNER,
                6,
                &tcp_flags(50001, 53219, 100, b"", 0x02),
                1,
            )),
            ether(&ip_packet(
                HOST,
                SCANNER,
                6,
                &tcp(50001, 53219, 50, b"old"),
                2,
            )),
            ether(&ip_packet(
                HOST,
                SCANNER,
                6,
                &tcp(50001, 53219, 101, b"new"),
                3,
            )),
        ]);
        let s = &tcp_streams(&pk, &[SCANNER])[0];
        assert_eq!(s.to_scanner, b"new");
        let offsets: Vec<_> = s
            .placements(Dir::ToScanner)
            .iter()
            .map(|p| p.offset)
            .collect();
        assert_eq!(offsets, vec![None, Some(0)]);
    }

    #[test]
    fn scanners_found_by_their_ports() {
        let pk = packets(&[
            ether(&ip_packet(
                HOST,
                [255; 4],
                17,
                &udp(55264, 52217, b"ssNR"),
                1,
            )),
            ether(&ip_packet(
                SCANNER,
                HOST,
                17,
                &udp(52217, 55264, b"ssNRxxxx"),
                2,
            )),
            ether(&ip_packet(
                HOST,
                [192, 0, 2, 99],
                6,
                &tcp(50000, 53219, 1, b""),
                3,
            )),
            ether(&ip_packet(
                HOST,
                [192, 0, 2, 7],
                6,
                &tcp(50000, 443, 1, b""),
                4,
            )),
        ]);
        assert_eq!(find_scanners(&pk), vec![SCANNER, [192, 0, 2, 99]]);
    }
}
