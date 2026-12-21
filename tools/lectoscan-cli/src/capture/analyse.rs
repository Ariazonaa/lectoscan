//! Summary of a scanner capture: control calls, SCSI sequence on the scan channel, status changes,
//! image info, scans and UDP (discovery, keep-alive, notices).
//!
//! The report holds no identifiers (no addresses, host IDs, JSON values). Identifiers and the
//! images are only handed out when asked for ([`Analysis::ids`], [`Analysis::images`]).

use std::collections::HashMap;

use lectoscan_proto::control::{CMD_JSON, CMD_REGISTER, json_reply};
use lectoscan_proto::frame::{CLIENT_HEADER, frame_spans};
use lectoscan_proto::probe::parse_probe_reply;
use lectoscan_proto::scsi::{parse_scsi_reply, parse_sense};
use lectoscan_proto::status::Status;
use serde_json::{Map, Value, json};

use super::net::{CONTROL_PORT, Dir, SCAN_PORT, Stream, tcp_streams, udp_datagrams};
use super::pcap::Packet;

/// A scan counts as started by the panel button when the button was seen this shortly before.
const BUTTON_WINDOW_US: u64 = 3_000_000;

/// Result of [`analyse`].
#[derive(Debug, Default)]
pub struct Analysis {
    /// The printable report, free of identifiers.
    pub report: Report,
    /// Identifiers and raw blocks (host MAC and ID, registration body, JSON bodies, E9/D4).
    pub ids: Map<String, Value>,
    /// Images per scan: (file name, JPEG bytes).
    pub images: Vec<(String, Vec<u8>)>,
}

/// The report: one JSON object per line when printed.
#[derive(Debug, Default, PartialEq)]
pub struct Report {
    pub control: Vec<Value>,
    pub scan_events: Vec<Vec<Value>>,
    pub udp: Vec<Value>,
    pub scans: Vec<Value>,
}

impl Report {
    /// The report as text lines.
    pub fn lines(&self) -> Vec<String> {
        let mut out = Vec::new();
        for c in &self.control {
            out.push(format!("CTRL {c}"));
        }
        for (i, evs) in self.scan_events.iter().enumerate() {
            out.push(format!("SCAN-CONNECTION {}", i + 1));
            for e in evs {
                out.push(format!("   {e}"));
            }
        }
        for u in &self.udp {
            out.push(format!("UDP  {u}"));
        }
        for s in &self.scans {
            out.push(format!("RESULT {s}"));
        }
        out
    }
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn be32(b: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(o..o + 4)?.try_into().ok()?))
}

/// Seconds since the first packet, rounded to 1/100.
fn secs(ts: u64, t0: u64) -> Value {
    json!((ts.saturating_sub(t0) as f64 / 1e4).round() / 100.0)
}

/// Frames of one direction of a stream (a broken tail is left out).
fn frames(buf: &[u8]) -> Vec<&[u8]> {
    frame_spans(buf).0.into_iter().map(|r| &buf[r]).collect()
}

/// Sorted key paths of a JSON blob (arrays: their first element), and the parsed value.
fn json_keys(blob: &[u8]) -> Option<(Vec<String>, Value)> {
    let end = blob.iter().position(|&b| b == 0).unwrap_or(blob.len());
    let v: Value = serde_json::from_slice(&blob[..end]).ok()?;
    fn walk(v: &Value, pre: &str, out: &mut Vec<String>) {
        match v {
            Value::Object(m) => {
                for (k, x) in m {
                    out.push(format!("{pre}{k}"));
                    walk(x, &format!("{pre}{k}."), out);
                }
            }
            Value::Array(a) => {
                if let Some(first) = a.first() {
                    walk(first, &format!("{pre}[]."), out);
                }
            }
            _ => {}
        }
    }
    let mut keys = Vec::new();
    walk(&v, "", &mut keys);
    keys.sort();
    keys.dedup();
    Some((keys, v))
}

fn control(s: &Stream, t0: u64, ids: &mut Map<String, Value>) -> Vec<Value> {
    let reqs = frames(&s.to_scanner);
    let reps: Vec<&[u8]> = frames(&s.from_scanner).into_iter().skip(1).collect();
    let mut out = Vec::new();
    for (i, f) in reqs.iter().enumerate() {
        let Some(cmd) = be32(f, 8) else { continue };
        let body = f.get(CLIENT_HEADER..).unwrap_or_default();
        let rep = reps.get(i).copied().unwrap_or_default();
        if let Some(mac) = f.get(16..22) {
            ids.entry("host_mac").or_insert_with(|| json!(hex(mac)));
        }
        let mut e = Map::new();
        e.insert("t".into(), secs(s.start, t0));
        e.insert("cmd".into(), json!(format!("0x{cmd:02x}")));
        e.insert("reply_len".into(), json!(rep.len()));
        if cmd == CMD_REGISTER && body.len() >= 84 {
            ids.insert("host_id".into(), json!(hex(&body[76..84])));
            ids.insert(
                "host_port".into(),
                json!(u16::from_be_bytes([body[18], body[19]])),
            );
            ids.insert("register_body".into(), json!(hex(body)));
            e.insert("flag".into(), json!(be32(body, 4)));
            e.insert(
                "status".into(),
                json!(hex(rep.get(12..16).unwrap_or_default())),
            );
        }
        if cmd == CMD_JSON && body.len() >= 20 {
            let sub = format!("0x{:04x}", u16::from_be_bytes([body[4], body[5]]));
            let req = json_keys(&body[20..]);
            let res = json_reply(rep).and_then(json_keys);
            e.insert("sub".into(), json!(sub));
            e.insert("req_keys".into(), json!(req.as_ref().map(|r| &r.0)));
            e.insert("rep_keys".into(), json!(res.as_ref().map(|r| &r.0)));
            let calls = ids.entry("json_calls").or_insert_with(|| json!([]));
            if let Some(a) = calls.as_array_mut() {
                a.push(json!({"sub": sub, "request": req.map(|r| r.1), "reply": res.map(|r| r.1)}));
            }
        }
        out.push(Value::Object(e));
    }
    out
}

#[derive(Default)]
struct Scan {
    t: Value,
    trigger: &'static str,
    images: Vec<(u8, Vec<u8>)>,
    cdbs: Vec<String>,
    e9: Option<String>,
    d4: Option<String>,
}

/// Length of the greeting the scanner sends first on a new connection.
const GREETING_LEN: usize = 16;

fn scan_channel(s: &Stream, t0: u64, scans: &mut Vec<Scan>) -> Vec<Value> {
    let reqs = frames(&s.to_scanner);
    // every SCSI reply is longer than the greeting; a capture started while the connection was
    // open has no greeting, and its first frame is already the first reply
    let mut reps = frames(&s.from_scanner);
    if reps.first().is_some_and(|f| f.len() == GREETING_LEN) {
        reps.remove(0);
    }
    let mut events = Vec::new();
    let mut last_c2: Option<(String, String, usize, String)> = None;
    let mut current: Option<usize> = None;
    let mut last_button: Option<u64> = None;
    let mut pos = 0;
    for (i, f) in reqs.iter().enumerate() {
        // time of the chunk this request started in
        let ts = s
            .marks_to
            .iter()
            .rev()
            .find(|(off, _)| *off <= pos)
            .map_or(s.start, |(_, ts)| *ts);
        pos += f.len();
        let body = f.get(CLIENT_HEADER..).unwrap_or_default();
        let (Some(cl), Some(in_len), Some(out_len)) = (be32(body, 0), be32(body, 4), be32(body, 8))
        else {
            continue;
        };
        let cdb = body.get(16..16 + cl as usize).unwrap_or_default();
        let out = body
            .get(32..)
            .map(|o| &o[..o.len().min(out_len as usize)])
            .unwrap_or_default();
        let (status, data) = match reps.get(i) {
            Some(r) => {
                let r = parse_scsi_reply(r);
                (i64::from(r.status), r.data)
            }
            None => (-1, Vec::new()),
        };
        let t = secs(ts, t0);
        let Some(&op) = cdb.first() else { continue };
        if op == 0xc2 {
            // bytes 6..8: double feed bit and error code (`Status::double_feed`, `error_code`)
            let state = (
                hex(data.get(3..5).unwrap_or_default()),
                hex(data.get(16..17).unwrap_or_default()),
                data.len(),
                hex(data.get(6..8).unwrap_or_default()),
            );
            if Status(data.clone()).button_requested() || data.get(4).is_some_and(|b| b & 1 != 0) {
                last_button = Some(ts);
            }
            if last_c2.as_ref() != Some(&state) {
                events.push(
                    json!({"t": t, "c2": {"b3_4": state.0, "state": state.1, "len": state.2, "b6_7": state.3}}),
                );
                last_c2 = Some(state);
            }
            continue;
        }
        if op == 0xd5 && current.is_none() {
            let pressed = last_button.is_some_and(|b| ts.saturating_sub(b) <= BUTTON_WINDOW_US);
            scans.push(Scan {
                t: t.clone(),
                trigger: if pressed { "button" } else { "pc" },
                ..Scan::default()
            });
            current = Some(scans.len() - 1);
        }
        let mut ev = Map::new();
        ev.insert("t".into(), t);
        ev.insert("cdb".into(), json!(hex(cdb)));
        ev.insert("in".into(), json!(in_len));
        ev.insert("out".into(), json!(out.len()));
        ev.insert("status".into(), json!(status));
        ev.insert("data_len".into(), json!(data.len()));
        if [0xe9, 0xd4, 0xd5, 0xf1, 0xee].contains(&op) {
            ev.insert("out_hex".into(), json!(hex(out)));
        }
        if op == 0x03
            && let Some(sn) = parse_sense(&data)
        {
            let eom = if sn.eom { " EOM" } else { "" };
            // ILI (byte 2 bit 5) with the information field: what a READ fell short by
            let ili = data.get(2).is_some_and(|b| b & 0x20 != 0);
            let info = if ili {
                format!(" ILI info {:08x}", sn.info)
            } else {
                String::new()
            };
            ev.insert(
                "sense".into(),
                json!(format!(
                    "{}/{:02x}/{:02x}{eom}{info}",
                    sn.key, sn.asc, sn.ascq
                )),
            );
        }
        let read = op == 0x28 && cl >= 6;
        if read && cdb[2] == 0x80 {
            ev.insert("image_info".into(), json!(hex(&data)));
        }
        events.push(Value::Object(ev));
        if let Some(sc) = current.map(|c| &mut scans[c]) {
            sc.cdbs.push(hex(cdb));
            match op {
                0xe9 => sc.e9 = Some(hex(out)),
                0xd4 => sc.d4 = Some(hex(out)),
                0x28 if read && cdb[2] == 0 => {
                    let side = cdb[5];
                    let chunk = data.get(2..).unwrap_or_default();
                    match sc.images.iter_mut().find(|(s, _)| *s == side) {
                        Some((_, blob)) => blob.extend_from_slice(chunk),
                        None => sc.images.push((side, chunk.to_vec())),
                    }
                }
                0xd6 => current = None,
                _ => {}
            }
        }
    }
    events
}

/// Analyses the packets; `scanners` are the scanner addresses.
pub fn analyse(pkts: &[Packet], scanners: &[[u8; 4]]) -> Analysis {
    let t0 = pkts.first().map_or(0, |p| p.ts_us);
    let mut a = Analysis::default();
    let mut scans = Vec::new();
    for s in tcp_streams(pkts, scanners) {
        match s.scanner_port {
            CONTROL_PORT => a.report.control.extend(control(&s, t0, &mut a.ids)),
            SCAN_PORT => a.report.scan_events.push(scan_channel(&s, t0, &mut scans)),
            _ => {}
        }
    }
    // UDP: one line per kind of datagram, with its count and first time
    let mut kinds: Vec<(Value, Value, usize, Option<String>)> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    for d in udp_datagrams(pkts, scanners) {
        let sport = match d.dir {
            Dir::FromScanner => json!(d.sport),
            Dir::ToScanner => json!("*"),
        };
        let p = &d.payload;
        let key = json!([
            d.dir.name(),
            sport,
            d.dport,
            p.len(),
            hex(p.get(..4).unwrap_or(p)),
            hex(p.get(4..8).unwrap_or_default())
        ]);
        let k = key.to_string();
        match index.get(&k) {
            Some(&i) => kinds[i].2 += 1,
            None => {
                let model = (d.dir == Dir::FromScanner)
                    .then(|| parse_probe_reply(p).map(|r| r.model))
                    .flatten();
                index.insert(k, kinds.len());
                kinds.push((secs(d.ts, t0), key, 1, model));
            }
        }
    }
    a.report.udp = kinds
        .into_iter()
        .map(|(t, key, n, model)| {
            let mut m = Map::new();
            m.insert("t".into(), t);
            m.insert("n".into(), json!(n));
            m.insert("key".into(), key);
            if let Some(model) = model {
                m.insert("model".into(), json!(model));
            }
            Value::Object(m)
        })
        .collect();
    let mut id_scans = Vec::new();
    for (n, sc) in scans.into_iter().enumerate() {
        let mut files = Map::new();
        for (side, blob) in sc.images {
            let name = format!("scan{}-side{side:02x}.jpg", n + 1);
            let trimmed = blob
                .iter()
                .rposition(|&b| b != 0)
                .map_or(&blob[..0], |i| &blob[..=i]);
            files.insert(
                name.clone(),
                json!({"bytes": blob.len(), "jpeg": blob.starts_with(&[0xff, 0xd8, 0xff]), "eoi": trimmed.ends_with(&[0xff, 0xd9])}),
            );
            a.images.push((name, blob));
        }
        id_scans.push(json!({"trigger": sc.trigger, "e9": sc.e9, "d4": sc.d4, "cdbs": sc.cdbs}));
        a.report.scans.push(
            json!({"t": sc.t, "trigger": sc.trigger, "e9": sc.e9, "d4": sc.d4, "files": files}),
        );
    }
    a.ids.insert("scans".into(), Value::Array(id_scans));
    a
}

#[cfg(test)]
mod tests {
    use super::{Packet, analyse, json};
    use crate::capture::pcap::parse;
    use crate::capture::testcap::{
        HOST, HOST_ID, MAC, SCANNER, conn, conn_without_greeting, ether, hex, ipv4,
        json_reply as json_reply_frame, pcapng, reply, scsi, udp,
    };
    use lectoscan_proto::frame::client_frame;

    pub(crate) const JPEG: &[u8] =
        b"\xff\xd8\xff\xe0JJJJJJJJJJJJJJJJJJJJJJJJJJJJJJJJJJJJJJJJJJJJJJJJJJ\xff\xd9";

    fn e9() -> Vec<u8> {
        let mut b = hex("012c012c000028d0000045a405");
        b.resize(32, 0);
        b
    }

    fn capture() -> Vec<Packet> {
        let mut reg = vec![0u8; 352];
        reg[0..4].copy_from_slice(&hex("01001e00"));
        reg[18..20].copy_from_slice(&55265u16.to_be_bytes());
        reg[76..84].copy_from_slice(&HOST_ID);
        let mut frames = conn(
            50001,
            &[client_frame(0x11, &reg, MAC, [0; 4])],
            &[reply(0, &[])],
            10,
        );
        let chunk = [&[0u8, 0][..], JPEG].concat();
        frames.extend(conn(
            50200,
            &[
                scsi(&hex("d50000010808"), 8, &[0; 8]),
                scsi(&hex("e9000000000000200000"), 0, &e9()),
                scsi(&hex("d40000005000"), 0, &[0; 80]),
                scsi(&hex("e00000000000"), 0, &[]),
                scsi(&hex("280000020000300000000000"), 0x30_0000, &[]),
                scsi(&hex("d60000000000"), 0, &[]),
            ],
            &[
                reply(0, &[0; 8]),
                reply(0, &[]),
                reply(0, &[]),
                reply(0, &[]),
                reply(2, &chunk),
                reply(0, &[]),
            ],
            20,
        ));
        parse(&pcapng(&frames)).unwrap().packets
    }

    #[test]
    fn identity_holds_host_id_mac_and_blocks() {
        let a = analyse(&capture(), &[SCANNER]);
        assert_eq!(a.ids["host_id"], json!(hex_str(&HOST_ID)));
        assert_eq!(a.ids["host_mac"], json!(hex_str(&MAC)));
        assert_eq!(a.ids["host_port"], json!(55265));
        assert_eq!(a.ids["scans"][0]["e9"], json!(hex_str(&e9())));
    }

    fn hex_str(b: &[u8]) -> String {
        super::hex(b)
    }

    #[test]
    fn front_side_image_without_chunk_prefix() {
        let a = analyse(&capture(), &[SCANNER]);
        assert_eq!(
            a.images,
            vec![("scan1-side00.jpg".to_string(), JPEG.to_vec())]
        );
        let f = &a.report.scans[0]["files"]["scan1-side00.jpg"];
        assert_eq!(f, &json!({"bytes": JPEG.len(), "jpeg": true, "eoi": true}));
    }

    #[test]
    fn scan_without_button_counts_as_pc_trigger() {
        let a = analyse(&capture(), &[SCANNER]);
        assert_eq!(a.report.scans[0]["trigger"], json!("pc"));
    }

    #[test]
    fn report_holds_no_host_id() {
        let a = analyse(&capture(), &[SCANNER]);
        let text = a.report.lines().join("\n");
        assert!(!text.contains(&hex_str(&HOST_ID)));
        assert!(!text.contains(&hex_str(&MAC)));
    }

    #[test]
    fn report_shows_calls_status_and_sense() {
        let a = analyse(&capture(), &[SCANNER]);
        assert_eq!(a.report.control[0]["cmd"], json!("0x11"));
        assert_eq!(a.report.control[0]["flag"], json!(0));
        let evs = &a.report.scan_events[0];
        let cdbs: Vec<_> = evs
            .iter()
            .map(|e| e["cdb"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(cdbs[0], "d50000010808");
        assert_eq!(evs[4]["status"], json!(2));
        assert_eq!(evs[1]["out_hex"], json!(hex_str(&e9())));
    }

    /// A sheet's end as the iX1600 reports it (made-up sizes): sense with EOM, ILI and the
    /// residue in the information field, then a status poll showing the double feed bit and an
    /// error code, then ScanSnap Home's `EE` with that code.
    fn sheet_end_capture(with_greeting: bool) -> Vec<Packet> {
        let mut sense = vec![0u8; 18];
        sense[0] = 0xf0;
        sense[2] = 0x60;
        sense[3..7].copy_from_slice(&0x0012_3456u32.to_be_bytes());
        sense[7] = 0x0a;
        let mut c2 = vec![0u8; 32];
        c2[3] = 0x80;
        c2[6] = 0x01;
        c2[7] = 0x42;
        let requests = [
            scsi(&hex("c2000000000000003000"), 0x30, &[]),
            scsi(&hex("030000001200"), 18, &[]),
            scsi(&hex("c2000000000000002000"), 0x20, &[]),
            scsi(&hex("ee0000000800"), 0, &hex("0000004200000000")),
        ];
        let replies = [
            reply(0, &[0u8; 48]),
            reply(0, &sense),
            reply(0, &c2),
            reply(0, &[]),
        ];
        let frames = if with_greeting {
            conn(50300, &requests, &replies, 40)
        } else {
            conn_without_greeting(50300, &requests, &replies, 40)
        };
        parse(&pcapng(&frames)).unwrap().packets
    }

    #[test]
    fn replies_pair_with_their_requests_without_the_greeting() {
        for with_greeting in [true, false] {
            let a = analyse(&sheet_end_capture(with_greeting), &[SCANNER]);
            let evs = &a.report.scan_events[0];
            assert_eq!(evs[0]["c2"]["len"], json!(48), "greeting {with_greeting}");
            assert_eq!(evs[1]["data_len"], json!(18), "greeting {with_greeting}");
            assert_eq!(evs[2]["c2"]["len"], json!(32), "greeting {with_greeting}");
        }
    }

    #[test]
    fn sense_status_and_ee_show_the_double_feed_bytes() {
        let a = analyse(&sheet_end_capture(false), &[SCANNER]);
        let evs = &a.report.scan_events[0];
        assert_eq!(evs[1]["sense"], json!("0/00/00 EOM ILI info 00123456"));
        assert_eq!(evs[2]["c2"]["b6_7"], json!("0142"));
        assert_eq!(evs[0]["c2"]["b6_7"], json!("0000"));
        assert_eq!(evs[3]["cdb"], json!("ee0000000800"));
        assert_eq!(evs[3]["out_hex"], json!("0000004200000000"));
    }

    #[test]
    fn json_calls_list_their_keys_only() {
        let req = lectoscan_proto::control::json_call(
            0x0410,
            Some(r#"{"version":1,"host_address":"192.0.2.2","current_user_id":"u-secret"}"#),
        );
        let frames = conn(
            50002,
            &[client_frame(0x41, &req, MAC, [0; 4])],
            &[json_reply_frame(
                r#"{"conn_user":{"users":[{"name":"Secret Name"}]}}"#,
            )],
            30,
        );
        let a = analyse(&parse(&pcapng(&frames)).unwrap().packets, &[SCANNER]);
        let c = &a.report.control[0];
        assert_eq!(c["sub"], json!("0x0410"));
        assert_eq!(
            c["req_keys"],
            json!(["current_user_id", "host_address", "version"])
        );
        assert_eq!(
            c["rep_keys"],
            json!(["conn_user", "conn_user.users", "conn_user.users.[].name"])
        );
        let text = a.report.lines().join("\n");
        assert!(!text.contains("u-secret") && !text.contains("Secret Name"));
        assert_eq!(
            a.ids["json_calls"][0]["request"]["current_user_id"],
            json!("u-secret")
        );
    }

    #[test]
    fn discovery_reply_shows_the_model() {
        let mut r = vec![0u8; 144];
        r[0..4].copy_from_slice(b"ssNR");
        r[20..24].copy_from_slice(&53218u32.to_be_bytes());
        r[24..28].copy_from_slice(&53219u32.to_be_bytes());
        r[104..119].copy_from_slice(b"ScanSnap iX1600");
        let frames = vec![
            ether(&ipv4(HOST, [255; 4], 17, &udp(55264, 52217, &[0; 32]), 1)),
            ether(&ipv4(SCANNER, HOST, 17, &udp(52217, 55264, &r), 2)),
            ether(&ipv4(SCANNER, HOST, 17, &udp(52217, 55264, &r), 3)),
        ];
        let a = analyse(&parse(&pcapng(&frames)).unwrap().packets, &[SCANNER]);
        assert_eq!(
            a.report.udp.len(),
            1,
            "broadcast probe is not to the scanner"
        );
        assert_eq!(a.report.udp[0]["n"], json!(2));
        assert_eq!(a.report.udp[0]["model"], json!("ScanSnap iX1600"));
    }
}
