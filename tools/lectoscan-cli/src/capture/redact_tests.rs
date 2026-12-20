//! Redaction tests with a synthetic capture full of made-up identifiers.

use lectoscan_proto::control::json_call;
use lectoscan_proto::frame::client_frame;
use lectoscan_proto::probe::probe;
use lectoscan_proto::scsi::scsi_request;

use super::analyse::analyse;
use super::net::{find_scanners, ipv4};
use super::pcap::{Capture, parse};
use super::redact::redact;
use super::testcap::{ctl_reply, greeting, hex, json_reply, reply, tcp, udp};

// Made-up identifiers; RFC 5737 addresses outside the 192.0.2.0/24 the placeholders use.
const H_IP: [u8; 4] = [198, 51, 100, 7];
const S_IP: [u8; 4] = [198, 51, 100, 41];
const H_ETH: [u8; 6] = [0x0a, 0x1b, 0x2c, 0x3d, 0x4e, 0x5f];
const S_ETH: [u8; 6] = [0x0c, 0x11, 0x22, 0x33, 0x44, 0x55];
const HDR_MAC: [u8; 6] = [0x0e, 0x99, 0x88, 0x77, 0x66, 0x54];
const HOST_ID: [u8; 8] = [0x8a, 0x7b, 0x6c, 0x5d, 0x4e, 0x3f, 0x20, 0x11];
const USER_ID: &str = "0123456789abcdef0123456789abcdef";
const PROF_ID: &str = "fedcba9876543210fedcba9876543210";
const SERIAL: &str = "AB12CD34EF";
const DEVICE: &str = "iX1600-AB12CD34EF";
const PC: &str = "ERIKA-PC";
const SECRET_TEXTS: [&str; 9] = [
    "Erika Musterfrau",
    PC,
    "Steuer 2026",
    "Belege von Erika",
    "erika@example.org",
    "Musterfunk",
    SERIAL,
    "secret pixels",
    "198.51.100.7",
];

fn ipv4_packet(src: [u8; 4], dst: [u8; 4], proto: u8, payload: &[u8], ident: u16) -> Vec<u8> {
    super::testcap::ipv4(src, dst, proto, payload, ident)
}

fn eth(src: [u8; 4], dst: [u8; 4], ip: &[u8]) -> Vec<u8> {
    let mac = |a: [u8; 4]| match a {
        H_IP => H_ETH,
        S_IP => S_ETH,
        [255, 255, 255, 255] => [0xff; 6],
        _ => [0x0c, 0x0d, 0x0e, 0x0f, 0x10, 0x12],
    };
    let mut e = mac(dst).to_vec();
    e.extend_from_slice(&mac(src));
    e.extend_from_slice(&[0x08, 0x00]);
    e.extend_from_slice(ip);
    e
}

/// The bytes of one direction cut into segments at `cuts`, each as a packet; the second segment
/// is logged twice (as pktmon does).
fn segments(
    src: [u8; 4],
    dst: [u8; 4],
    sport: u16,
    dport: u16,
    data: &[u8],
    cuts: &[usize],
    ident: &mut u16,
) -> Vec<Vec<u8>> {
    let mut bounds = vec![0];
    bounds.extend(cuts.iter().copied().filter(|&c| c < data.len()));
    bounds.push(data.len());
    bounds.sort_unstable();
    let mut out = Vec::new();
    for (k, w) in bounds.windows(2).enumerate() {
        let seg = tcp(sport, dport, 1000 + w[0] as u32, &data[w[0]..w[1]]);
        *ident += 1;
        let p = eth(src, dst, &ipv4_packet(src, dst, 6, &seg, *ident));
        if k == 1 {
            out.push(p.clone());
        }
        out.push(p);
    }
    out
}

fn connection(
    port: u16,
    scanner_port: u16,
    to: &[u8],
    from: &[u8],
    cuts: &[usize],
    ident: &mut u16,
) -> Vec<Vec<u8>> {
    let mut f = segments(H_IP, S_IP, port, scanner_port, to, cuts, ident);
    f.extend(segments(S_IP, H_IP, scanner_port, port, from, cuts, ident));
    f
}

fn ctl(cmd: u32, body: &[u8], rep: Vec<u8>) -> (Vec<u8>, Vec<u8>) {
    let mut from = greeting();
    from.extend(rep);
    (client_frame(cmd, body, HDR_MAC, [0; 4]), from)
}

fn scsi(cdb: &[u8], in_len: u32, out: &[u8]) -> Vec<u8> {
    client_frame(1, &scsi_request(cdb, in_len, out), HDR_MAC, H_IP)
}

fn jpeg() -> Vec<u8> {
    let mut j = vec![0xff, 0xd8];
    let exif = b"Exif\0\0Erika Musterfrau";
    j.extend_from_slice(&[0xff, 0xe1, 0, exif.len() as u8 + 2]);
    j.extend_from_slice(exif);
    j.extend_from_slice(&[0xff, 0xdb, 0x00, 0x43, 0x00]);
    j.extend((1..=64).map(|x| x as u8));
    j.extend_from_slice(&[0xff, 0xc0, 0x00, 0x11, 0x08, 0x03, 0x40, 0x0a, 0x30, 3]);
    j.extend_from_slice(&[1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1]);
    j.extend_from_slice(&[
        0xff, 0xda, 0x00, 0x0c, 3, 1, 0, 2, 0x11, 3, 0x11, 0, 0x3f, 0,
    ]);
    j.extend_from_slice(b"secret pixels \x12\x34\xff\x00 secret pixels");
    j.extend_from_slice(&[0xff, 0xd9]);
    j
}

fn discovery_reply() -> Vec<u8> {
    let mut r = vec![0u8; 144];
    r[0..4].copy_from_slice(b"ssNR");
    r[16..20].copy_from_slice(&S_IP);
    r[20..24].copy_from_slice(&53218u32.to_be_bytes());
    r[24..28].copy_from_slice(&53219u32.to_be_bytes());
    r[104..119].copy_from_slice(b"ScanSnap iX1600");
    r[124..132].copy_from_slice(&HOST_ID);
    r[132..142].copy_from_slice(SERIAL.as_bytes());
    r
}

fn status_c2() -> Vec<u8> {
    let mut s = vec![0u8; 0x30];
    s[3] = 0x80;
    s[16] = 0xe0;
    s
}

fn capture_bytes() -> Vec<u8> {
    let mut id = 0u16;
    let mut frames = Vec::new();
    // discovery: broadcast probe from the host, reply from the scanner
    let pr = probe(H_IP.into(), H_ETH, 1);
    frames.push(eth(
        H_IP,
        [255; 4],
        &ipv4_packet(H_IP, [255; 4], 17, &udp(55264, 52217, &pr), 1),
    ));
    frames.push(eth(
        S_IP,
        H_IP,
        &ipv4_packet(S_IP, H_IP, 17, &udp(52217, 55264, &discovery_reply()), 2),
    ));
    // not scanner traffic: left out
    frames.push(eth(
        H_IP,
        [198, 51, 100, 53],
        &ipv4_packet(
            H_IP,
            [198, 51, 100, 53],
            17,
            &udp(5353, 53, b"\x12\x34erika-laptop.example"),
            3,
        ),
    ));
    // control: device name, registration, announce, user list
    let mut name = vec![0u8; 96];
    name[8..8 + DEVICE.len()].copy_from_slice(DEVICE.as_bytes());
    let (to, from) = ctl(0x13, &[], ctl_reply([1, 0, 0, 0], &name));
    frames.extend(connection(50001, 53219, &to, &from, &[30], &mut id));
    let mut reg = vec![0u8; 352];
    reg[0..4].copy_from_slice(&hex("01001e00"));
    reg[12..16].copy_from_slice(&H_IP);
    reg[18..20].copy_from_slice(&55265u16.to_be_bytes());
    reg[76..84].copy_from_slice(&HOST_ID);
    let (to, from) = ctl(0x11, &reg, ctl_reply([1, 0, 0, 0], &[0; 4]));
    frames.extend(connection(50002, 53219, &to, &from, &[100], &mut id));
    let announce = format!(
        r#"{{"version":1,"function_level":2,"current_user_id":"{USER_ID}","host_address":"198.51.100.7","host_port":55265}}"#
    );
    let (to, from) = ctl(
        0x41,
        &json_call(0x0410, Some(&announce)),
        ctl_reply([1, 0, 0, 0], &[0; 4]),
    );
    frames.extend(connection(50003, 53219, &to, &from, &[70], &mut id));
    let users = format!(
        r#"{{"conn_user":{{"select":{{"id":"{hid}"}},"users":[{{"name":"{PC}","app_ver":1,"host_id":"{hid}","scloud_user":"erika@example.org"}}]}},"profiles":[{{"prof_id":"{PROF_ID}","prof_name":"Steuer 2026","prof_desc":"Belege von Erika","user_name":"Erika Musterfrau","user_id":"{USER_ID}","host_address":"198.51.100.7","mac":"0A-1B-2C-3D-4E-5F","ssid":"Musterfunk","feed":"normal","scan_info":[{{"color_mode":"color"}}]}}],"version":1}}"#,
        hid = super::testcap::hex_text(&HOST_ID)
    );
    let (to, from) = ctl(0x41, &json_call(0x0100, None), json_reply(&users));
    // cut inside the user name
    let cut = from.windows(5).position(|w| w == b"Erika").unwrap() + 2;
    frames.extend(connection(50004, 53219, &to, &from, &[cut], &mut id));
    // the PC name as UTF-16 in a binary reply
    let wide: Vec<u8> = PC.bytes().flat_map(|c| [c, 0]).collect();
    let (to, from) = ctl(
        0x30,
        &[],
        ctl_reply([1, 0, 0, 0], &[[0u8; 4].as_slice(), &wide].concat()),
    );
    frames.extend(connection(50005, 53219, &to, &from, &[], &mut id));
    // unknown traffic with the scanner: blanked
    frames.extend(connection(
        50006,
        80,
        b"GET /?ssid=Musterfunk HTTP/1.1\r\n\r\n",
        b"HTTP/1.1 200 OK\r\n\r\nMusterfunk",
        &[],
        &mut id,
    ));
    // scan channel
    let j = jpeg();
    let mut vpd = vec![0u8; 0x20];
    vpd[4..17].copy_from_slice(format!("SN {SERIAL}").as_bytes());
    let mut e9 = hex("012c012c000028d0000045a405");
    e9.resize(32, 0);
    let reqs = [
        scsi(&hex("1201f0008b00"), 0x8b, &[]),
        scsi(&hex("c2000000000000003000"), 0x30, &[]),
        scsi(&hex("d50000010808"), 8, &[0; 8]),
        scsi(&hex("e9000000000000200000"), 0, &e9),
        scsi(&hex("d40000005000"), 0, &[0; 80]),
        scsi(&hex("e00000000000"), 0, &[]),
        scsi(&hex("280000020000300000000000"), 0x30_0000, &[]),
        scsi(&hex("280000020000300000000001"), 0x30_0000, &[]),
        scsi(&hex("030000001200"), 0x12, &[]),
        scsi(&hex("280080000000000020000000"), 0x20, &[]),
        scsi(&hex("d60000000000"), 0, &[]),
    ];
    let reps = [
        reply(0, &vpd),
        reply(0, &status_c2()),
        reply(0, &[0; 8]),
        reply(0, &[]),
        reply(0, &[]),
        reply(0, &[]),
        reply(0, &[&[0u8, 0][..], &j[..60]].concat()),
        reply(2, &[&[0u8, 1][..], &j[60..]].concat()),
        reply(0, &hex("f00060002e57440a00000000000000000000")),
        reply(
            0,
            &hex("00000a30000011680000000000000a300000034101000000012c012c00000000"),
        ),
        reply(0, &[]),
    ];
    let to = reqs.concat();
    let mut from = greeting();
    from.extend(reps.concat());
    // cut inside the image and inside a frame header
    let img_at = from.windows(4).position(|w| w == b"secr").unwrap() + 3;
    frames.extend(connection(
        50200,
        53218,
        &to,
        &from,
        &[45, img_at, 300],
        &mut id,
    ));
    super::testcap::pcapng(&frames)
}

fn redacted() -> (Vec<u8>, super::redact::Summary) {
    let mut cap = parse(&capture_bytes()).unwrap();
    redact(&mut cap, &[]).unwrap()
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

#[test]
fn the_synthetic_capture_holds_every_secret() {
    // guards the test itself: each secret is really in the input (some cut across packets)
    let mut input = capture_bytes();
    let cap = parse(&input).unwrap();
    for s in super::net::tcp_streams(&cap.packets, &find_scanners(&cap.packets)) {
        input.extend_from_slice(&s.to_scanner);
        input.extend_from_slice(&s.from_scanner);
    }
    for s in SECRET_TEXTS {
        assert!(
            contains(&input, s.as_bytes()),
            "{s} missing from the test capture"
        );
    }
    for raw in [&H_IP[..], &S_IP, &H_ETH, &S_ETH, &HDR_MAC, &HOST_ID] {
        assert!(contains(&input, raw));
    }
}

#[test]
fn no_identifier_or_image_content_is_left() {
    let (out, _) = redacted();
    for s in SECRET_TEXTS
        .iter()
        .chain(&[DEVICE, USER_ID, PROF_ID, "198.51.100.41", "erika-laptop"])
    {
        assert!(
            !contains(&out, s.as_bytes()),
            "{s} still in the redacted capture"
        );
    }
    let hid = super::testcap::hex_text(&HOST_ID);
    for raw in [
        &H_IP[..],
        &S_IP,
        &H_ETH,
        &S_ETH,
        &HDR_MAC,
        &HOST_ID,
        hid.as_bytes(),
        b"0A-1B-2C-3D-4E-5F",
    ] {
        assert!(
            !contains(&out, raw),
            "{raw:02x?} still in the redacted capture"
        );
    }
    let wide: Vec<u8> = PC.bytes().flat_map(|c| [c, 0]).collect();
    assert!(!contains(&out, &wide), "UTF-16 name found");
    assert!(!contains(&out, b"Musterfunk"));
}

#[test]
fn analysis_shows_the_same_calls_and_statuses() {
    let before = parse(&capture_bytes()).unwrap();
    let (out, _) = redacted();
    let after = parse(&out).unwrap();
    let a = analyse(&before.packets, &find_scanners(&before.packets));
    let b = analyse(&after.packets, &find_scanners(&after.packets));
    assert!(!a.report.control.is_empty() && !a.report.scans.is_empty());
    assert_eq!(a.report, b.report);
    assert_eq!(
        b.report.scans[0]["files"]["scan1-side00.jpg"]["jpeg"],
        serde_json::json!(true)
    );
    assert_eq!(
        b.report.udp[0]["model"],
        serde_json::json!("ScanSnap iX1600")
    );
}

#[test]
fn image_keeps_its_headers_and_length_but_not_its_content() {
    let (out, sum) = redacted();
    let after = parse(&out).unwrap();
    let a = analyse(&after.packets, &find_scanners(&after.packets));
    let (_, img) = &a.images[0];
    let orig = jpeg();
    assert_eq!(img.len(), orig.len());
    let sof = orig.windows(2).position(|w| w == [0xff, 0xc0]).unwrap();
    assert_eq!(
        img[sof..sof + 19],
        orig[sof..sof + 19],
        "frame header (size) kept"
    );
    assert!(img.ends_with(&[0xff, 0xd9]));
    assert!(!contains(img, b"Erika") && !contains(img, b"secret"));
    assert_eq!((sum.images, sum.image_bytes), (1, orig.len()));
}

#[test]
fn same_value_same_placeholder_everywhere() {
    let (out, _) = redacted();
    let after = parse(&out).unwrap();
    let a = analyse(&after.packets, &find_scanners(&after.packets));
    // the host's address in the IP header and in the JSON text
    let host_pkt = after
        .packets
        .iter()
        .find_map(|p| ipv4(p).filter(|ip| ip.dst == find_scanners(&after.packets)[0]))
        .unwrap();
    let host = std::net::Ipv4Addr::from(host_pkt.src).to_string();
    let calls = a.ids["json_calls"].as_array().unwrap();
    assert_eq!(calls[0]["request"]["host_address"], serde_json::json!(host));
    let list = &calls[1]["reply"];
    // the user's ID in the announce and in the profile; the host ID in the list and the registration
    assert_eq!(
        calls[0]["request"]["current_user_id"],
        list["profiles"][0]["user_id"]
    );
    assert_eq!(
        list["conn_user"]["select"]["id"],
        list["conn_user"]["users"][0]["host_id"]
    );
    assert_eq!(a.ids["host_id"], list["conn_user"]["users"][0]["host_id"]);
    assert_ne!(
        list["profiles"][0]["prof_id"],
        list["profiles"][0]["user_id"]
    );
    // non-identifying values stay
    assert_eq!(list["profiles"][0]["feed"], serde_json::json!("normal"));
    assert_eq!(list["version"], serde_json::json!(1));
}

#[test]
fn packets_keep_their_length_and_get_valid_checksums() {
    let before = parse(&capture_bytes()).unwrap();
    let (out, sum) = redacted();
    let after = parse(&out).unwrap();
    assert_eq!(sum.packets_dropped, 1, "the name lookup");
    assert_eq!(after.packets.len(), before.packets.len() - 1);
    let kept: Vec<_> = before
        .packets
        .iter()
        .filter(|p| !contains(&p.data, b"erika-laptop"))
        .collect();
    let mut tcp_packets = 0;
    for (b, a) in kept.iter().zip(&after.packets) {
        assert_eq!(b.data.len(), a.data.len());
        assert_eq!(b.ts_us, a.ts_us);
        let ip = ipv4(a).unwrap();
        assert_eq!(
            fold(&a.data[ip.ip..ip.header_end], 0),
            0xffff,
            "IP header checksum"
        );
        if ip.proto == 17 && a.data[ip.header_end + 6..ip.header_end + 8] == [0, 0] {
            continue; // UDP without checksum stays so
        }
        tcp_packets += 1;
        let mut pseudo = 0u32;
        for w in [&ip.src[..2], &ip.src[2..], &ip.dst[..2], &ip.dst[2..]] {
            pseudo += u32::from(u16::from_be_bytes([w[0], w[1]]));
        }
        pseudo += u32::from(ip.proto) + (ip.end - ip.header_end) as u32;
        assert_eq!(
            fold(&a.data[ip.header_end..ip.end], pseudo),
            0xffff,
            "TCP/UDP checksum"
        );
    }
    assert_eq!(sum.checksums_fixed, tcp_packets);
}

fn fold(data: &[u8], mut sum: u32) -> u16 {
    for c in data.chunks(2) {
        sum += u32::from(u16::from_be_bytes([c[0], *c.get(1).unwrap_or(&0)]));
    }
    while sum > 0xffff {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    sum as u16
}

#[test]
fn summary_counts_what_was_replaced() {
    let (_, sum) = redacted();
    assert_eq!(sum.macs, 3, "host, scanner, client header");
    assert_eq!(sum.ips, 2);
    assert!(sum.ids >= 3, "host ID, user ID, profile ID");
    assert!(sum.texts >= 6);
    assert!(sum.text_places > sum.texts, "texts found again elsewhere");
    assert_eq!(
        sum.blanked_payloads, 2,
        "both directions of the web request"
    );
    assert_eq!(sum.password_fields, 0);
}

#[test]
fn registration_password_field_is_cleared() {
    let mut body = vec![0u8; 96];
    body[20..30].copy_from_slice(b"\x01\x02\x03\x04\x05\x06\x07\x08\x09\x0a");
    let mut id = 0;
    let (to, from) = ctl(0x11, &body, ctl_reply([1, 0, 0, 0], &[0; 4]));
    let frames = connection(50001, 53219, &to, &from, &[], &mut id);
    let mut cap = parse(&super::testcap::pcapng(&frames)).unwrap();
    let (out, sum) = redact(&mut cap, &[]).unwrap();
    assert_eq!(sum.password_fields, 1);
    assert!(!contains(&out, b"\x01\x02\x03\x04\x05\x06\x07\x08\x09\x0a"));
}

#[test]
fn metadata_and_other_blocks_are_left_out() {
    let mut file = capture_bytes();
    // a name resolution block naming the PC
    let mut nrb = vec![1, 0, 12, 0, 198, 51, 100, 7];
    nrb.extend_from_slice(b"ERIKA-PC");
    nrb.extend_from_slice(&[0; 4]);
    nrb.extend_from_slice(&[0; 4]);
    let n = (12 + nrb.len()) as u32;
    file.extend_from_slice(&4u32.to_le_bytes());
    file.extend_from_slice(&n.to_le_bytes());
    file.extend_from_slice(&nrb);
    file.extend_from_slice(&n.to_le_bytes());
    let mut cap: Capture = parse(&file).unwrap();
    let (out, sum) = redact(&mut cap, &[]).unwrap();
    assert_eq!(sum.metadata_removed, 1);
    assert!(!contains(&out, b"ERIKA-PC"));
}

#[test]
fn a_capture_without_scanner_traffic_is_refused() {
    let frames = vec![eth(
        H_IP,
        [198, 51, 100, 53],
        &ipv4_packet(H_IP, [198, 51, 100, 53], 17, &udp(5353, 53, b"x"), 1),
    )];
    let mut cap = parse(&super::testcap::pcapng(&frames)).unwrap();
    assert!(redact(&mut cap, &[]).unwrap_err().contains("--scanner"));
    let (_, sum) = redact(&mut cap, &[[198, 51, 100, 53]]).unwrap();
    assert_eq!(sum.packets_kept, 1);
}

#[test]
fn classic_pcap_stays_classic_pcap() {
    let ng = parse(&capture_bytes()).unwrap();
    let frames: Vec<Vec<u8>> = ng.packets.iter().map(|p| p.data.clone()).collect();
    let mut cap = parse(&super::testcap::pcap(&frames)).unwrap();
    let (out, _) = redact(&mut cap, &[]).unwrap();
    assert_eq!(out[..4], [0xd4, 0xc3, 0xb2, 0xa1]);
    assert!(!contains(&out, SERIAL.as_bytes()));
}

#[test]
fn texts_in_binary_data_keep_vendor_and_model_names() {
    let (out, _) = redacted();
    assert!(contains(&out, b"ScanSnap iX1600"));
}

#[test]
fn a_segment_far_behind_the_stream_is_blanked() {
    // sequence numbers 1 GiB apart: the far segment is not part of the reassembled stream
    let seg = |seq: u32, data: &[u8], ident: u16| {
        eth(
            S_IP,
            H_IP,
            &ipv4_packet(S_IP, H_IP, 6, &tcp(53218, 50300, seq, data), ident),
        )
    };
    let frames = vec![seg(0, b"near", 1), seg(0x4000_0000, b"Erika Musterfrau", 2)];
    let mut cap = parse(&super::testcap::pcapng(&frames)).unwrap();
    let (out, _) = redact(&mut cap, &[]).unwrap();
    assert!(!contains(&out, b"Erika Musterfrau"));
}

#[test]
fn a_large_reply_without_its_request_is_blanked_as_image() {
    let mut id = 0;
    let big = [&[0u8, 0][..], &jpeg(), &[b'P'; 400]].concat();
    let to = scsi(&hex("e00000000000"), 0, &[]);
    let mut from = greeting();
    from.extend(reply(0, &[]));
    from.extend(reply(2, &big));
    let frames = connection(50200, 53218, &to, &from, &[], &mut id);
    let mut cap = parse(&super::testcap::pcapng(&frames)).unwrap();
    let (out, sum) = redact(&mut cap, &[]).unwrap();
    assert_eq!(sum.images, 1);
    assert!(!contains(&out, b"secret pixels") && !contains(&out, b"PPPPPP"));
}
