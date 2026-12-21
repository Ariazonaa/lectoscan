//! Builders for synthetic captures in tests (documentation addresses, made-up identifiers).

use lectoscan_proto::frame::client_frame;
use lectoscan_proto::scsi::scsi_request;

pub const SCANNER: [u8; 4] = [192, 0, 2, 41];
pub const HOST: [u8; 4] = [192, 0, 2, 2];
pub const HOST_ETH: [u8; 6] = [0x02, 0x00, 0x00, 0x00, 0x0a, 0x01];
pub const SCANNER_ETH: [u8; 6] = [0x02, 0x00, 0x00, 0x00, 0x0b, 0x02];
/// Host MAC in the ssNR client header (differs from the Ethernet one, as behind a VPN adapter).
pub const MAC: [u8; 6] = [0x02, 0x00, 0x00, 0x00, 0x00, 0x01];
pub const HOST_ID: [u8; 8] = [0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88];

pub fn ipv4(src: [u8; 4], dst: [u8; 4], proto: u8, payload: &[u8], ident: u16) -> Vec<u8> {
    let mut h = vec![0x45, 0];
    h.extend_from_slice(&(20 + payload.len() as u16).to_be_bytes());
    h.extend_from_slice(&ident.to_be_bytes());
    h.extend_from_slice(&[0, 0, 64, proto, 0, 0]);
    h.extend_from_slice(&src);
    h.extend_from_slice(&dst);
    h.extend_from_slice(payload);
    h
}

pub fn tcp_flags(sport: u16, dport: u16, seq: u32, payload: &[u8], flags: u8) -> Vec<u8> {
    let mut t = Vec::new();
    t.extend_from_slice(&sport.to_be_bytes());
    t.extend_from_slice(&dport.to_be_bytes());
    t.extend_from_slice(&seq.to_be_bytes());
    t.extend_from_slice(&[0; 4]);
    t.extend_from_slice(&[5 << 4, flags, 0xff, 0xff, 0, 0, 0, 0]);
    t.extend_from_slice(payload);
    t
}

pub fn tcp(sport: u16, dport: u16, seq: u32, payload: &[u8]) -> Vec<u8> {
    tcp_flags(sport, dport, seq, payload, 0x18)
}

pub fn udp(sport: u16, dport: u16, payload: &[u8]) -> Vec<u8> {
    let mut u = Vec::new();
    u.extend_from_slice(&sport.to_be_bytes());
    u.extend_from_slice(&dport.to_be_bytes());
    u.extend_from_slice(&(8 + payload.len() as u16).to_be_bytes());
    u.extend_from_slice(&[0, 0]);
    u.extend_from_slice(payload);
    u
}

/// Ethernet frame; the MACs follow from the IP addresses (scanner or host).
pub fn ether(ip: &[u8]) -> Vec<u8> {
    let mac = |a: &[u8]| {
        if a == SCANNER {
            SCANNER_ETH
        } else if a == HOST {
            HOST_ETH
        } else {
            [0xff; 6]
        }
    };
    let mut e = mac(&ip[16..20]).to_vec();
    e.extend_from_slice(&mac(&ip[12..16]));
    e.extend_from_slice(&[0x08, 0x00]);
    e.extend_from_slice(ip);
    e
}

fn block(btype: u32, mut body: Vec<u8>) -> Vec<u8> {
    body.resize(body.len().div_ceil(4) * 4, 0);
    let n = (12 + body.len()) as u32;
    let mut b = btype.to_le_bytes().to_vec();
    b.extend_from_slice(&n.to_le_bytes());
    b.extend_from_slice(&body);
    b.extend_from_slice(&n.to_le_bytes());
    b
}

/// pcapng with one Ethernet interface; packet `i` at `1000 * i` microseconds.
pub fn pcapng(frames: &[Vec<u8>]) -> Vec<u8> {
    let mut shb = 0x1a2b_3c4du32.to_le_bytes().to_vec();
    shb.extend_from_slice(&[1, 0, 0, 0]);
    shb.extend_from_slice(&(-1i64).to_le_bytes());
    let mut out = block(0x0a0d_0d0a, shb);
    out.extend(block(1, vec![1, 0, 0, 0, 0, 0, 0, 0]));
    for (i, f) in frames.iter().enumerate() {
        let mut epb = vec![0; 8];
        epb.extend_from_slice(&(1000 * i as u32).to_le_bytes());
        epb.extend_from_slice(&(f.len() as u32).to_le_bytes());
        epb.extend_from_slice(&(f.len() as u32).to_le_bytes());
        epb.extend_from_slice(f);
        out.extend(block(6, epb));
    }
    out
}

/// Classic little-endian pcap; packet `i` at 1 s + `i` microseconds.
pub fn pcap(frames: &[Vec<u8>]) -> Vec<u8> {
    let mut out = vec![0xd4, 0xc3, 0xb2, 0xa1, 2, 0, 4, 0];
    out.extend_from_slice(&[0; 8]);
    out.extend_from_slice(&65535u32.to_le_bytes());
    out.extend_from_slice(&1u32.to_le_bytes());
    for (i, f) in frames.iter().enumerate() {
        for v in [1, i as u32, f.len() as u32, f.len() as u32] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out.extend_from_slice(f);
    }
    out
}

/// Scan-channel reply frame with status and data.
pub fn reply(status: u32, data: &[u8]) -> Vec<u8> {
    let mut r = (40 + data.len() as u32).to_be_bytes().to_vec();
    r.extend_from_slice(b"ssNR");
    r.extend_from_slice(&0u32.to_be_bytes());
    r.extend_from_slice(&status.to_be_bytes());
    r.extend_from_slice(&[0; 24]);
    r.extend_from_slice(data);
    r
}

/// Control reply frame: 16-byte header (status at 12) followed by `data`.
pub fn ctl_reply(status: [u8; 4], data: &[u8]) -> Vec<u8> {
    let mut r = (16 + data.len() as u32).to_be_bytes().to_vec();
    r.extend_from_slice(b"ssNR");
    r.extend_from_slice(&[0; 4]);
    r.extend_from_slice(&status);
    r.extend_from_slice(data);
    r
}

/// JSON reply of a 0x41 call: 36-byte head with the exact JSON length at 32..36 (LE).
pub fn json_reply(json: &str) -> Vec<u8> {
    let mut data = vec![0; 20];
    data[16..20].copy_from_slice(&(json.len() as u32).to_le_bytes());
    data.extend_from_slice(json.as_bytes());
    ctl_reply([1, 0, 0, 0], &data)
}

pub fn greeting() -> Vec<u8> {
    let mut g = 16u32.to_be_bytes().to_vec();
    g.extend_from_slice(b"ssNR");
    g.extend_from_slice(&[0; 8]);
    g
}

/// One TCP connection as two packets: all requests, then the greeting and all replies.
pub fn conn(port: u16, requests: &[Vec<u8>], replies: &[Vec<u8>], ident: u16) -> Vec<Vec<u8>> {
    let mut from_s = vec![greeting()];
    from_s.extend_from_slice(replies);
    conn_from(port, requests, &from_s, ident)
}

/// As [`conn`], but recorded from the middle of the connection: the greeting is not in it.
pub fn conn_without_greeting(
    port: u16,
    requests: &[Vec<u8>],
    replies: &[Vec<u8>],
    ident: u16,
) -> Vec<Vec<u8>> {
    conn_from(port, requests, replies, ident)
}

fn conn_from(port: u16, requests: &[Vec<u8>], replies: &[Vec<u8>], ident: u16) -> Vec<Vec<u8>> {
    let scanner_port = if port > 50100 { 53218 } else { 53219 };
    let to_s: Vec<u8> = requests.concat();
    let from_s: Vec<u8> = replies.concat();
    vec![
        ether(&ipv4(
            HOST,
            SCANNER,
            6,
            &tcp(port, scanner_port, 1, &to_s),
            ident,
        )),
        ether(&ipv4(
            SCANNER,
            HOST,
            6,
            &tcp(scanner_port, port, 1, &from_s),
            ident + 1,
        )),
    ]
}

/// Scan-channel request with the host IP in the extra field.
pub fn scsi(cdb: &[u8], in_len: u32, out: &[u8]) -> Vec<u8> {
    client_frame(1, &scsi_request(cdb, in_len, out), MAC, HOST)
}

pub fn hex_text(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

pub fn hex(s: &str) -> Vec<u8> {
    (0..s.len() / 2)
        .map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap())
        .collect()
}
