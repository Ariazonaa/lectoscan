//! Makes a capture safe to post: identifiers are replaced, images blanked, the rest stays.
//!
//! Every replacement has the same length as the original, so frame lengths, TCP sequence numbers
//! and the protocol structure stay intact and the redacted file can still be analysed. The same
//! value always gets the same placeholder (in headers, binary fields and text), so connections
//! and calls still match up. What is replaced:
//!
//! - MAC addresses (link layer, ssNR client headers, discovery probes) and IPv4 addresses (IP
//!   headers, binary fields, text such as `host_address`), as raw bytes and as text
//! - host IDs (registration, discovery) and every ID, name, description, address and Wi-Fi name in
//!   the JSON of control calls (users, profiles), by key
//! - printable texts of 6 or more characters in binary protocol data (serial numbers, device
//!   names), except vendor and model names
//! - the password field of the registration (older models send the encoded Wi-Fi password)
//! - all image data on the scan channel: JPEG headers stay, the image content becomes zeros
//!
//! Packets that are not traffic with the scanner (or discovery) are left out, payloads of unknown
//! traffic with the scanner are zeroed, and the file keeps no comments, interface names or other
//! metadata. Checksums are recomputed (or zeroed for cut-off packets).

use std::collections::HashMap;
use std::net::Ipv4Addr;
use std::ops::Range;

use lectoscan_proto::frame::{CLIENT_HEADER, frame_spans};

use super::net::{
    self, CONTROL_PORT, DISCOVERY_PORT, Dir, PROTO_TCP, PROTO_UDP, SCAN_PORT, has_magic, ipv4,
    ipv4_in, link_addresses, tcp_streams, transport,
};
use super::pcap::Capture;

/// Shortest printable text in binary data that is replaced.
const MIN_RUN: usize = 6;
/// Scan-channel replies with more data than this are image data whatever the request was.
const MAX_NON_IMAGE_REPLY: usize = 256;

/// What [`redact`] replaced (counts only, never values).
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Summary {
    pub packets_kept: usize,
    pub packets_dropped: usize,
    pub macs: usize,
    pub mac_places: usize,
    pub ips: usize,
    pub ip_places: usize,
    pub ids: usize,
    pub id_places: usize,
    pub texts: usize,
    pub text_places: usize,
    pub images: usize,
    pub image_bytes: usize,
    pub password_fields: usize,
    pub blanked_payloads: usize,
    pub checksums_fixed: usize,
    pub checksums_zeroed: usize,
    pub metadata_removed: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Mac,
    Ip,
    Id,
    Text,
}

impl Summary {
    fn count(&mut self, kind: Kind) {
        match kind {
            Kind::Mac => self.mac_places += 1,
            Kind::Ip => self.ip_places += 1,
            Kind::Id => self.id_places += 1,
            Kind::Text => self.text_places += 1,
        }
    }
}

/// Real values and their placeholders.
#[derive(Default)]
struct Secrets {
    macs: Vec<([u8; 6], [u8; 6])>,
    ips: Vec<([u8; 4], [u8; 4])>,
    ids: Vec<(Vec<u8>, Vec<u8>)>,
    texts: Vec<(Vec<u8>, Vec<u8>)>,
    labels: HashMap<&'static str, usize>,
}

fn special_mac(m: [u8; 6]) -> bool {
    m[0] & 1 != 0 || m == [0; 6]
}

fn special_ip(a: [u8; 4]) -> bool {
    a == [0; 4] || a == [255; 4] || a[0] >= 224 || a[0] == 127
}

impl Secrets {
    fn mac(&mut self, m: [u8; 6]) -> [u8; 6] {
        if special_mac(m) {
            return m;
        }
        if let Some((_, p)) = self.macs.iter().find(|(r, _)| *r == m) {
            return *p;
        }
        let n = self.macs.len() as u32 + 1;
        let b = n.to_be_bytes();
        let p = [0x02, 0x00, 0x00, b[1], b[2], b[3]];
        self.macs.push((m, p));
        p
    }

    fn ip(&mut self, a: [u8; 4]) -> [u8; 4] {
        if special_ip(a) {
            return a;
        }
        if a[3] == 255 {
            return [192, 0, 2, 255]; // a subnet's broadcast address
        }
        if let Some((_, p)) = self.ips.iter().find(|(r, _)| *r == a) {
            return *p;
        }
        // a documentation address (RFC 5737) whose text is as long as the original's, so the
        // text form stays a plain address; the first free one of any length otherwise
        let len = Ipv4Addr::from(a).to_string().len();
        let nets = [[192, 0, 2], [198, 51, 100], [203, 0, 113]];
        let free = |c: &[u8; 4]| !self.ips.iter().any(|(r, p)| p == c || r == c) && *c != a;
        let all = nets
            .iter()
            .flat_map(|n| (1..=254u8).map(move |x| [n[0], n[1], n[2], x]));
        let p = all
            .clone()
            .find(|c| Ipv4Addr::from(*c).to_string().len() == len && free(c))
            .or_else(|| all.clone().find(|c| free(c)))
            .unwrap_or([192, 0, 2, 254]);
        self.ips.push((a, p));
        p
    }

    fn id(&mut self, raw: &[u8]) -> Vec<u8> {
        if raw.iter().all(|&b| b == 0) {
            return raw.to_vec();
        }
        if let Ok(m) = <[u8; 6]>::try_from(raw)
            && let Some((_, p)) = self.macs.iter().find(|(r, _)| *r == m)
        {
            return p.to_vec();
        }
        if let Some((_, p)) = self.ids.iter().find(|(r, _)| r == raw) {
            return p.clone();
        }
        let n = (self.ids.len() as u32 + 1).to_be_bytes();
        let mut p = vec![0; raw.len()];
        let k = raw.len().min(4);
        p[raw.len() - k..].copy_from_slice(&n[4 - k..]);
        if raw.len() > 4 {
            p[0] = 0xee;
        }
        self.ids.push((raw.to_vec(), p.clone()));
        p
    }

    fn text(&mut self, raw: &[u8], label: &'static str) -> Vec<u8> {
        if let Some((_, p)) = self.texts.iter().find(|(r, _)| r == raw) {
            return p.clone();
        }
        let n = self.labels.entry(label).or_insert(0);
        *n += 1;
        let p = fit(label, *n, raw.len());
        self.texts.push((raw.to_vec(), p.clone()));
        p
    }
}

/// `label` and number, padded with `_` to exactly `len` bytes (shortened when it does not fit).
fn fit(label: &str, n: usize, len: usize) -> Vec<u8> {
    let s = format!("{label}{n}");
    let d = n.to_string();
    let mut v = if s.len() <= len {
        s.into_bytes()
    } else if d.len() <= len {
        let mut v = vec![b'x'; len - d.len()];
        v.extend_from_slice(d.as_bytes());
        v
    } else {
        vec![b'x'; len]
    };
    v.resize(len, b'_');
    v
}

/// Dotted text of `ip` with exactly `len` characters (octets padded with zeros); `0.0.0.0` padded
/// when the address is longer than `len`.
fn fit_ip(ip: [u8; 4], len: usize) -> Vec<u8> {
    let mut parts: Vec<String> = ip.iter().map(u8::to_string).collect();
    if parts.iter().map(String::len).sum::<usize>() + 3 > len {
        parts = vec!["0".into(); 4];
    }
    let mut extra = len.saturating_sub(parts.iter().map(String::len).sum::<usize>() + 3);
    for p in parts.iter_mut().rev() {
        while extra > 0 && p.len() < 3 {
            p.insert(0, '0');
            extra -= 1;
        }
    }
    let mut v = parts.join(".").into_bytes();
    v.resize(len, b'0');
    v
}

fn hex_text(b: &[u8], upper: bool) -> Vec<u8> {
    b.iter()
        .map(|x| {
            if upper {
                format!("{x:02X}")
            } else {
                format!("{x:02x}")
            }
        })
        .collect::<String>()
        .into_bytes()
}

fn mac_text(m: &[u8; 6], sep: &str, upper: bool) -> Vec<u8> {
    m.iter()
        .map(|x| String::from_utf8(hex_text(&[*x], upper)).unwrap_or_default())
        .collect::<Vec<_>>()
        .join(sep)
        .into_bytes()
}

/// A byte buffer under redaction: a stream direction or a datagram payload.
#[derive(Default)]
struct Buf {
    data: Vec<u8>,
    /// JSON texts (names are replaced there by key, not by value).
    json: Vec<Range<usize>>,
    /// Image data (already blanked; skipped by the value search).
    images: Vec<Range<usize>>,
}

fn zero(b: &mut [u8]) -> bool {
    let any = b.iter().any(|&x| x != 0);
    b.fill(0);
    any
}

/// A word that names a vendor, product or model, a short version string or a magic.
fn allowed_word(w: &[u8]) -> bool {
    const NAMES: [&[u8]; 8] = [
        b"FUJITSU",
        b"Fujitsu",
        b"PFU",
        b"RICOH",
        b"Ricoh",
        b"ScanSnap",
        b"ssNR",
        b"VENS",
    ];
    let model = |prefix: &[u8]| {
        w.strip_prefix(prefix).is_some_and(|rest| {
            let digits = rest.iter().take_while(|c| c.is_ascii_digit()).count();
            (3..=4).contains(&digits) && rest.len() - digits <= 1
        })
    };
    NAMES.contains(&w)
        || w == b"V2ss"
        || w.len() <= 4
        || [&b"iX"[..], b"SV", b"S", b"N"].into_iter().any(model)
}

/// Replaces the known MAC and IPv4 addresses and IDs (as raw bytes) in binary data.
fn replace_raw(data: &mut [u8], secrets: &Secrets, sum: &mut Summary) {
    let mut pats: Vec<(&[u8], &[u8], Kind)> = Vec::new();
    pats.extend(
        secrets
            .macs
            .iter()
            .map(|(r, p)| (&r[..], &p[..], Kind::Mac)),
    );
    pats.extend(secrets.ips.iter().map(|(r, p)| (&r[..], &p[..], Kind::Ip)));
    pats.extend(
        secrets
            .ids
            .iter()
            .filter(|(r, _)| r.len() >= 4)
            .map(|(r, p)| (&r[..], &p[..], Kind::Id)),
    );
    pats.sort_by_key(|(r, _, _)| std::cmp::Reverse(r.len()));
    for (find, repl, kind) in pats {
        if find == repl {
            continue;
        }
        let mut i = 0;
        while i + find.len() <= data.len() {
            if &data[i..i + find.len()] == find {
                data[i..i + find.len()].copy_from_slice(repl);
                sum.count(kind);
                i += find.len();
            } else {
                i += 1;
            }
        }
    }
}

/// Replaces the known identifiers in binary data, then printable texts of [`MIN_RUN`] or more
/// characters, except vendor and model names; the texts are remembered so their other
/// occurrences are found too.
fn redact_runs(data: &mut [u8], secrets: &mut Secrets, sum: &mut Summary) {
    replace_raw(data, secrets, sum);
    let mut i = 0;
    while i < data.len() {
        if !(0x20..0x7f).contains(&data[i]) {
            i += 1;
            continue;
        }
        let start = i;
        while i < data.len() && (0x20..0x7f).contains(&data[i]) {
            i += 1;
        }
        let run = &data[start..i];
        let first = run[0];
        let allowed = run.len() < MIN_RUN
            || run.iter().all(|&c| c == first)
            || run
                .split(|&c| c == b' ')
                .filter(|w| !w.is_empty())
                .all(allowed_word);
        if !allowed {
            let p = secrets.text(run, "text");
            data[start..i].copy_from_slice(&p);
            sum.count(Kind::Text);
        }
    }
}

/// Label for the string values of a JSON key, `None` when the key is not sensitive.
fn sensitive_key(key: &str) -> Option<&'static str> {
    let k = key.to_ascii_lowercase();
    let words: Vec<&str> = k.split(['_', '-', '.']).collect();
    let has = |w: &[&str]| words.iter().any(|x| w.contains(x));
    let contains = |w: &[&str]| w.iter().any(|x| k.contains(x));
    if contains(&["ssid", "wifi", "wlan"]) {
        Some("wifi")
    } else if k.ends_with("id") || contains(&["uuid", "guid"]) {
        Some("id")
    } else if contains(&["desc", "comment", "memo", "note", "title"]) {
        Some("text")
    } else if contains(&["user", "owner", "account", "login", "mail"]) {
        Some("user")
    } else if k.contains("prof") && k.contains("name") {
        Some("profile")
    } else if contains(&["name", "serial", "pass", "token", "secret"]) {
        Some("name")
    } else if contains(&["addr", "host", "server", "domain", "path", "folder", "url"])
        || has(&[
            "ip", "mac", "sn", "key", "pc", "computer", "device", "dir", "uri", "share",
        ])
    {
        Some("host")
    } else {
        None
    }
}

fn is_hex(b: &[u8]) -> bool {
    b.iter().all(u8::is_ascii_hexdigit)
}

fn parse_hex(b: &[u8]) -> Vec<u8> {
    b.chunks(2)
        .map(|c| u8::from_str_radix(std::str::from_utf8(c).unwrap_or("00"), 16).unwrap_or(0))
        .collect()
}

/// MAC text (`aa:bb:cc:dd:ee:ff` or with `-`): the address and the separator.
fn parse_mac_text(b: &[u8]) -> Option<([u8; 6], u8)> {
    if b.len() != 17 || !b":-".contains(&b[2]) {
        return None;
    }
    let sep = b[2];
    let mut m = [0u8; 6];
    for (i, part) in b.split(|&c| c == sep).enumerate() {
        if i >= 6 || part.len() != 2 || !is_hex(part) {
            return None;
        }
        m[i] = parse_hex(part)[0];
    }
    Some((m, sep))
}

/// Placeholder for one JSON string value (raw bytes between the quotes), same length.
fn json_value(
    raw: &[u8],
    label: Option<&'static str>,
    secrets: &mut Secrets,
) -> Option<(Vec<u8>, Kind)> {
    if raw.is_empty() {
        return None;
    }
    if let Some(ip) = std::str::from_utf8(raw)
        .ok()
        .and_then(|s| s.parse::<Ipv4Addr>().ok())
    {
        let p = secrets.ip(ip.octets());
        return (p != ip.octets()).then(|| (fit_ip(p, raw.len()), Kind::Ip));
    }
    if let Some((m, sep)) = parse_mac_text(raw) {
        let p = secrets.mac(m);
        let upper = raw.iter().any(u8::is_ascii_uppercase);
        return (p != m).then(|| (mac_text(&p, &(sep as char).to_string(), upper), Kind::Mac));
    }
    let label = label?;
    if raw.len() >= 8 && raw.len().is_multiple_of(2) && is_hex(raw) {
        let p = secrets.id(&parse_hex(raw));
        return Some((
            hex_text(&p, raw.iter().any(u8::is_ascii_uppercase)),
            Kind::Id,
        ));
    }
    Some((secrets.text(raw, label), Kind::Text))
}

/// Replaces sensitive string values in a JSON text in place; stops at the end of the outermost
/// value or at a NUL byte. Returns where the JSON ends.
fn redact_json(data: &mut [u8], secrets: &mut Secrets, sum: &mut Summary) -> usize {
    enum Ctx {
        Obj { key: Option<String>, want_key: bool },
        Arr { key: Option<String> },
    }
    let mut stack: Vec<Ctx> = Vec::new();
    let mut i = 0;
    while i < data.len() {
        match data[i] {
            0 => return i,
            b'{' => stack.push(Ctx::Obj {
                key: None,
                want_key: true,
            }),
            b'[' => {
                let key = match stack.last() {
                    Some(Ctx::Obj { key, .. } | Ctx::Arr { key }) => key.clone(),
                    None => None,
                };
                stack.push(Ctx::Arr { key });
            }
            b'}' | b']' => {
                stack.pop();
                if stack.is_empty() {
                    return i + 1;
                }
            }
            b',' => {
                if let Some(Ctx::Obj { want_key, .. }) = stack.last_mut() {
                    *want_key = true;
                }
            }
            b'"' => {
                let start = i + 1;
                let mut end = start;
                while end < data.len() && data[end] != b'"' {
                    end += if data[end] == b'\\' { 2 } else { 1 };
                }
                let end = end.min(data.len());
                let raw = &data[start..end];
                match stack.last_mut() {
                    Some(Ctx::Obj {
                        key,
                        want_key: want @ true,
                    }) => {
                        *key = Some(String::from_utf8_lossy(raw).into_owned());
                        *want = false;
                    }
                    ctx => {
                        let key = match ctx {
                            Some(Ctx::Obj { key, .. } | Ctx::Arr { key }) => key.as_deref(),
                            None => None,
                        };
                        let label = key.and_then(sensitive_key);
                        if let Some((p, kind)) = json_value(raw, label, secrets) {
                            data[start..end].copy_from_slice(&p);
                            sum.count(kind);
                        }
                    }
                }
                i = end;
            }
            _ => {}
        }
        i += 1;
    }
    data.len()
}

/// Blanks an image: a JPEG keeps its markers and headers (size, tables, JFIF), its content and
/// any other metadata become zeros; anything else becomes zeros completely.
fn blank_image(img: &mut [u8]) {
    if !img.starts_with(&[0xff, 0xd8]) {
        img.fill(0);
        return;
    }
    let mut i = 2;
    loop {
        if i + 4 > img.len() || img[i] != 0xff {
            let from = i.min(img.len());
            zero(&mut img[from..]);
            return;
        }
        let m = img[i + 1];
        if m == 0xff {
            i += 1;
            continue;
        }
        if m == 0xd8 || m == 0x01 || (0xd0..=0xd7).contains(&m) {
            i += 2;
            continue;
        }
        if m == 0xd9 {
            zero(&mut img[i + 2..]);
            return;
        }
        let len = usize::from(u16::from_be_bytes([img[i + 2], img[i + 3]]));
        let end = (i + 2 + len).min(img.len());
        if len < 2 {
            zero(&mut img[i..]);
            return;
        }
        match m {
            0xe0 if img[i + 4..end].starts_with(b"JFIF\0") => {}
            0xe0..=0xef | 0xfe => {
                zero(&mut img[i + 4..end]);
            }
            0xda => {
                // entropy-coded data up to the end-of-image marker (FF D9 cannot occur inside it)
                let eoi = img[end..]
                    .windows(2)
                    .rposition(|w| w == [0xff, 0xd9])
                    .map(|p| end + p);
                match eoi {
                    Some(p) => {
                        zero(&mut img[end..p]);
                        zero(&mut img[p + 2..]);
                    }
                    None => {
                        zero(&mut img[end..]);
                    }
                }
                return;
            }
            _ => {}
        }
        i = end;
    }
}

fn be32(b: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(o..o + 4)?.try_into().ok()?))
}

/// Whether `data` up to a NUL byte is one complete JSON text.
fn is_json(data: &[u8]) -> bool {
    let end = data.iter().position(|&b| b == 0).unwrap_or(data.len());
    serde_json::from_slice::<serde_json::Value>(&data[..end]).is_ok()
}

/// JSON in a control frame and whether it is complete: at `at` if a `{` is there (where the
/// protocol puts it), otherwise the first `{"` from `from` that starts complete JSON.
fn json_start(f: &[u8], at: usize, from: usize) -> Option<(usize, bool)> {
    if f.get(at) == Some(&b'{') {
        return Some((at, is_json(&f[at..])));
    }
    let tail = f.get(from..)?;
    (0..tail.len().saturating_sub(1))
        .filter(|&p| tail[p..].starts_with(b"{\""))
        .find(|&p| is_json(&tail[p..]))
        .map(|p| (from + p, true))
}

/// The encoded Wi-Fi password in the registration (`0x11`) of the older `VENS` models (body
/// bytes 20..68, `lectoscan_proto::ix500::registration_body`): its digits become `0`, whatever
/// its length (a one-character password is only three digits, shorter than the text runs that
/// are replaced anyway). Returns whether there was one.
fn blank_vens_password(f: &mut [u8]) -> bool {
    if f.get(4..8) != Some(b"VENS") || be32(f, 8) != Some(0x11) {
        return false;
    }
    let Some(field) = f.get_mut(CLIENT_HEADER + 20..CLIENT_HEADER + 68) else {
        return false;
    };
    let mut any = false;
    for c in field.iter_mut().filter(|c| **c != 0) {
        *c = b'0';
        any = true;
    }
    any
}

/// Redacts one control frame from `head` on: JSON by key, the rest as binary data. Broken JSON
/// gets both treatments.
fn control_frame(
    buf: &mut Buf,
    span: Range<usize>,
    head: usize,
    json_at: usize,
    secrets: &mut Secrets,
    sum: &mut Summary,
) {
    let f = &mut buf.data[span.clone()];
    if blank_vens_password(f) {
        sum.count(Kind::Text);
    }
    match json_start(f, json_at, head) {
        Some((j, complete)) => {
            redact_runs(&mut f[head..j], secrets, sum);
            let end = j + redact_json(&mut f[j..], secrets, sum);
            if complete {
                redact_runs(&mut f[end..], secrets, sum);
                buf.json.push(span.start + j..span.start + end);
            } else {
                redact_runs(&mut f[j..], secrets, sum);
            }
        }
        None => redact_runs(f.get_mut(head..).unwrap_or_default(), secrets, sum),
    }
}

/// Zeroes what follows the last complete frame (a cut or unreadable rest).
fn blank_tail(buf: &mut Buf, end: usize, sum: &mut Summary) {
    if zero(&mut buf.data[end..]) {
        sum.blanked_payloads += 1;
    }
}

fn control_stream(to: &mut Buf, from: &mut Buf, secrets: &mut Secrets, sum: &mut Summary) {
    let (reqs, end) = frame_spans(&to.data);
    blank_tail(to, end, sum);
    for span in reqs {
        let f = &mut to.data[span.clone()];
        if be32(f, 8) == Some(0x11) && f.len() >= CLIENT_HEADER + 84 {
            // older models put the encoded Wi-Fi password here; the iX1600 sends zeros
            if zero(&mut f[CLIENT_HEADER + 20..CLIENT_HEADER + 68]) {
                sum.password_fields += 1;
            }
        }
        control_frame(to, span, CLIENT_HEADER, CLIENT_HEADER + 20, secrets, sum);
    }
    let (reps, end) = frame_spans(&from.data);
    blank_tail(from, end, sum);
    for span in reps {
        control_frame(from, span, 16, 36, secrets, sum);
    }
}

fn scan_stream(to: &mut Buf, from: &mut Buf, secrets: &mut Secrets, sum: &mut Summary) {
    let (reqs, end) = frame_spans(&to.data);
    blank_tail(to, end, sum);
    let (reps, end) = frame_spans(&from.data);
    blank_tail(from, end, sum);
    // the 16-byte greeting comes first; replies pair with requests in order
    let skip = usize::from(reps.first().is_some_and(|r| r.len() == 16));
    let mut cdbs = Vec::new();
    for span in &reqs {
        let f = &mut to.data[span.clone()];
        let cl = be32(f, CLIENT_HEADER).unwrap_or(0) as usize;
        cdbs.push(
            f.get(CLIENT_HEADER + 16..CLIENT_HEADER + 16 + cl.min(16))
                .unwrap_or_default()
                .to_vec(),
        );
        redact_runs(
            f.get_mut(CLIENT_HEADER + 32..).unwrap_or_default(),
            secrets,
            sum,
        );
    }
    let mut images: Vec<Vec<Range<usize>>> = Vec::new();
    let mut current: HashMap<u8, usize> = HashMap::new();
    for (i, rep) in reps.iter().skip(skip).enumerate() {
        let data = (rep.start + 40).min(rep.end)..rep.end;
        redact_runs(&mut from.data[rep.start + 16..data.start], secrets, sum);
        if data.is_empty() {
            continue;
        }
        // an image chunk by its request, or by its size if the request is missing
        let cdb = cdbs.get(i).map_or(&[][..], Vec::as_slice);
        let image_read = cdb.first() == Some(&0x28) && cdb.len() >= 6 && cdb[2] == 0;
        if !image_read && data.len() <= MAX_NON_IMAGE_REPLY {
            redact_runs(&mut from.data[data], secrets, sum);
            continue;
        }
        // READ chunks start with two bytes (side, chunk) before the image data
        let (side, chunk) = if image_read {
            (cdb[5], (data.start + 2).min(data.end)..data.end)
        } else {
            (0xff, data)
        };
        let starts_image = from.data[chunk.clone()].starts_with(&[0xff, 0xd8, 0xff]);
        match current.get(&side) {
            Some(&k) if !starts_image => images[k].push(chunk),
            _ => {
                current.insert(side, images.len());
                images.push(vec![chunk]);
            }
        }
    }
    for ranges in images {
        let mut img: Vec<u8> = ranges
            .iter()
            .flat_map(|r| from.data[r.clone()].to_vec())
            .collect();
        blank_image(&mut img);
        sum.images += 1;
        sum.image_bytes += img.len();
        let mut pos = 0;
        for r in ranges {
            let n = r.len();
            from.data[r.clone()].copy_from_slice(&img[pos..pos + n]);
            pos += n;
            from.images.push(r);
        }
    }
}

/// Discovery, keep-alive and notices: known identifiers and texts after the magic.
fn datagram(data: &mut [u8], secrets: &mut Secrets, sum: &mut Summary) {
    redact_runs(data.get_mut(4..).unwrap_or_default(), secrets, sum);
}

/// Learns the identifiers in known places of a datagram (probe: host MAC; reply: host ID).
fn learn_datagram(data: &[u8], from_discovery_port: bool, secrets: &mut Secrets) {
    if !from_discovery_port {
        if let Some(m) = data.get(12..18).and_then(|m| <[u8; 6]>::try_from(m).ok()) {
            secrets.mac(m);
        }
    } else if let Some(id) = data.get(124..132) {
        secrets.id(id);
    }
}

/// A copy of one discovery reply that is safe to post, for `lectoscan find --all`: the sender's
/// address and, at the places every known layout uses, the scanner's address and MAC, the
/// registered host's address and ID are replaced, then texts like serial numbers and device names
/// (same rules as for captures). Replacements keep the length; the tag stays.
pub fn redact_discovery(reply: &[u8], sender: Ipv4Addr) -> Vec<u8> {
    let mut secrets = Secrets::default();
    let mut sum = Summary::default();
    secrets.ip(sender.octets());
    for o in [16, 120] {
        if let Some(ip) = reply
            .get(o..o + 4)
            .and_then(|b| <[u8; 4]>::try_from(b).ok())
        {
            secrets.ip(ip);
        }
    }
    if let Some(m) = reply.get(28..34).and_then(|b| <[u8; 6]>::try_from(b).ok()) {
        secrets.mac(m);
    }
    learn_datagram(reply, true, &mut secrets);
    // the iX2500's 164-byte reply names the computer selected on its panel at 148 (snapctl
    // docs/protocol.md section 2.2)
    if let Some(id) = reply.get(148..164) {
        secrets.id(id);
    }
    let mut out = reply.to_vec();
    datagram(&mut out, &mut secrets, &mut sum);
    out
}

fn learn_control(to: &[u8], secrets: &mut Secrets) {
    for span in frame_spans(to).0 {
        let f = &to[span];
        if let Some(m) = f.get(16..22).and_then(|m| <[u8; 6]>::try_from(m).ok()) {
            secrets.mac(m);
        }
        if be32(f, 8) == Some(0x11)
            && let Some(id) = f.get(CLIENT_HEADER + 76..CLIENT_HEADER + 84)
        {
            secrets.id(id);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Boundary {
    None,
    /// No hex digit (or MAC separator) right before or after.
    Hex,
    /// No digit or dot right before or after.
    Ip,
}

impl Boundary {
    fn ok(self, c: Option<&u8>) -> bool {
        let Some(&c) = c else { return true };
        match self {
            Boundary::None => true,
            Boundary::Hex => !(c.is_ascii_hexdigit() || c == b':' || c == b'-'),
            Boundary::Ip => !(c.is_ascii_digit() || c == b'.'),
        }
    }
}

struct Pattern {
    find: Vec<u8>,
    repl: Vec<u8>,
    kind: Kind,
    boundary: Boundary,
    outside_json: bool,
}

fn patterns(s: &Secrets) -> Vec<Pattern> {
    let mut out = Vec::new();
    let mut add = |find: Vec<u8>, repl: Vec<u8>, kind, boundary, outside_json| {
        if find != repl && !find.is_empty() {
            out.push(Pattern {
                find,
                repl,
                kind,
                boundary,
                outside_json,
            });
        }
    };
    for (m, p) in &s.macs {
        add(m.to_vec(), p.to_vec(), Kind::Mac, Boundary::None, false);
        for sep in [":", "-", ""] {
            for upper in [false, true] {
                add(
                    mac_text(m, sep, upper),
                    mac_text(p, sep, upper),
                    Kind::Mac,
                    Boundary::Hex,
                    false,
                );
            }
        }
    }
    for (a, p) in &s.ips {
        add(a.to_vec(), p.to_vec(), Kind::Ip, Boundary::None, false);
        let text = Ipv4Addr::from(*a).to_string().into_bytes();
        let n = text.len();
        add(text, fit_ip(*p, n), Kind::Ip, Boundary::Ip, false);
    }
    for (r, p) in &s.ids {
        if r.len() >= 4 {
            add(r.clone(), p.clone(), Kind::Id, Boundary::None, false);
        }
        for upper in [false, true] {
            add(
                hex_text(r, upper),
                hex_text(p, upper),
                Kind::Id,
                Boundary::Hex,
                false,
            );
        }
    }
    for (r, p) in &s.texts {
        if r.len() >= 4 {
            add(r.clone(), p.clone(), Kind::Text, Boundary::None, true);
            let wide = |b: &[u8]| b.iter().flat_map(|&c| [c, 0]).collect::<Vec<u8>>();
            add(wide(r), wide(p), Kind::Text, Boundary::None, true);
        }
    }
    out.sort_by_key(|p| std::cmp::Reverse(p.find.len()));
    out
}

/// Replaces every remaining occurrence of a known value in a buffer.
fn replace_known(buf: &mut Buf, pats: &[Pattern], sum: &mut Summary) {
    let mut free = Vec::new();
    let mut pos = 0;
    let mut images = buf.images.clone();
    images.sort_by_key(|r| r.start);
    for r in images {
        if r.start > pos {
            free.push(pos..r.start);
        }
        pos = pos.max(r.end);
    }
    free.push(pos..buf.data.len());
    for p in pats {
        for region in &free {
            let mut i = region.start;
            while i + p.find.len() <= region.end {
                let Some(off) = buf.data[i..region.end]
                    .windows(p.find.len())
                    .position(|w| w == p.find.as_slice())
                else {
                    break;
                };
                let at = i + off;
                let end = at + p.find.len();
                let in_json = buf.json.iter().any(|r| r.contains(&at));
                let bounded = p
                    .boundary
                    .ok(at.checked_sub(1).and_then(|b| buf.data.get(b)))
                    && p.boundary.ok(buf.data.get(end));
                if bounded && !(p.outside_json && in_json) {
                    buf.data[at..end].copy_from_slice(&p.repl);
                    sum.count(p.kind);
                    i = end;
                } else {
                    i = at + 1;
                }
            }
        }
    }
}

fn ones_complement(data: &[u8], mut sum: u32) -> u16 {
    for c in data.chunks(2) {
        sum += u32::from(u16::from_be_bytes([c[0], *c.get(1).unwrap_or(&0)]));
    }
    while sum > 0xffff {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    !(sum as u16)
}

/// Recomputes the IPv4 header checksum and the TCP/UDP checksum (zeroed when the packet was cut).
fn fix_checksums(link: u32, data: &mut [u8], sum: &mut Summary) {
    let Some(ip) = ipv4_in(link, data) else {
        return;
    };
    data[ip.ip + 10..ip.ip + 12].fill(0);
    let c = ones_complement(&data[ip.ip..ip.header_end], 0);
    data[ip.ip + 10..ip.ip + 12].copy_from_slice(&c.to_be_bytes());
    let at = match ip.proto {
        PROTO_TCP => 16,
        PROTO_UDP => 6,
        _ => return,
    };
    let s = ip.header_end;
    if ip.fragment || s + at + 2 > ip.end {
        return;
    }
    if ip.truncated {
        data[s + at..s + at + 2].fill(0);
        sum.checksums_zeroed += 1;
        return;
    }
    if ip.proto == PROTO_UDP && data[s + 6..s + 8] == [0, 0] {
        return; // no checksum in use
    }
    data[s + at..s + at + 2].fill(0);
    let seg_len = ip.end - s;
    let mut pseudo = 0u32;
    for w in [&ip.src[..2], &ip.src[2..], &ip.dst[..2], &ip.dst[2..]] {
        pseudo += u32::from(u16::from_be_bytes([w[0], w[1]]));
    }
    pseudo += u32::from(ip.proto) + seg_len as u32;
    let mut c = ones_complement(&data[s..ip.end], pseudo);
    if ip.proto == PROTO_UDP && c == 0 {
        c = 0xffff;
    }
    data[s + at..s + at + 2].copy_from_slice(&c.to_be_bytes());
    sum.checksums_fixed += 1;
}

/// Redacts the capture; `scanners` adds scanner addresses to the ones found by their ports.
/// Returns the new file and what was replaced.
pub fn redact(cap: &mut Capture, scanners: &[[u8; 4]]) -> Result<(Vec<u8>, Summary), String> {
    let found = net::scanners(&cap.packets, scanners)?;
    let mut sum = Summary {
        metadata_removed: cap.dropped_metadata,
        ..Summary::default()
    };
    let mut secrets = Secrets::default();
    // which packets stay: traffic with a scanner, and discovery
    let keep: Vec<bool> = cap
        .packets
        .iter()
        .map(|p| {
            ipv4(p).is_some_and(|ip| {
                found.contains(&ip.src)
                    || found.contains(&ip.dst)
                    || (ip.proto == PROTO_UDP
                        && transport(p, &ip).is_some_and(|t| {
                            t.sport == DISCOVERY_PORT || t.dport == DISCOVERY_PORT
                        }))
            })
        })
        .collect();
    sum.packets_kept = keep.iter().filter(|&&k| k).count();
    sum.packets_dropped = keep.len() - sum.packets_kept;

    // 1. learn: addresses in the headers, identifiers in known protocol fields
    for (p, _) in cap.packets.iter().zip(&keep).filter(|(_, k)| **k) {
        for r in link_addresses(p.link, &p.data) {
            secrets.mac(p.data[r].try_into().expect("6 bytes"));
        }
        if let Some(ip) = ipv4(p) {
            secrets.ip(ip.src);
            secrets.ip(ip.dst);
            if ip.proto == PROTO_UDP
                && let Some(t) = transport(p, &ip)
                && has_magic(&p.data[t.payload.clone()])
            {
                learn_datagram(&p.data[t.payload], t.sport == DISCOVERY_PORT, &mut secrets);
            }
        }
    }
    // TCP with a scanner is always kept, so the streams hold no dropped packet
    let mut streams = tcp_streams(&cap.packets, &found);
    for s in &streams {
        if s.scanner_port == CONTROL_PORT {
            learn_control(&s.to_scanner, &mut secrets);
        }
    }

    // 2. protocol-aware redaction of streams and datagrams
    let mut bufs: Vec<(Buf, Buf)> = Vec::new();
    for s in &mut streams {
        let mut to = Buf {
            data: std::mem::take(&mut s.to_scanner),
            ..Buf::default()
        };
        let mut from = Buf {
            data: std::mem::take(&mut s.from_scanner),
            ..Buf::default()
        };
        match s.scanner_port {
            CONTROL_PORT => control_stream(&mut to, &mut from, &mut secrets, &mut sum),
            SCAN_PORT => scan_stream(&mut to, &mut from, &mut secrets, &mut sum),
            _ => {
                // unknown traffic with the scanner (a web page, ...): nothing of it is kept
                for b in [&mut to, &mut from] {
                    if zero(&mut b.data) {
                        sum.blanked_payloads += 1;
                    }
                }
            }
        }
        bufs.push((to, from));
    }
    // datagrams and other payloads, per packet
    let mut dgrams: Vec<(usize, Range<usize>, Buf)> = Vec::new();
    for (i, p) in cap.packets.iter_mut().enumerate() {
        if !keep[i] {
            continue;
        }
        let Some(ip) = ipv4(p) else { continue };
        let t = transport(p, &ip);
        match (&t, ip.proto) {
            (Some(_), PROTO_TCP) => {}
            (Some(t), PROTO_UDP) if has_magic(&p.data[t.payload.clone()]) => {
                let mut b = Buf {
                    data: p.data[t.payload.clone()].to_vec(),
                    ..Buf::default()
                };
                datagram(&mut b.data, &mut secrets, &mut sum);
                dgrams.push((i, t.payload.clone(), b));
            }
            (Some(t), _) => {
                if zero(&mut p.data[t.payload.clone()]) {
                    sum.blanked_payloads += 1;
                }
            }
            (None, _) => {
                // fragments, ICMP (which quotes other packets) and anything else
                let keep_head = if ip.proto == 1 { 8 } else { 0 };
                let from = (ip.header_end + keep_head).min(ip.end);
                if zero(&mut p.data[from..ip.end]) {
                    sum.blanked_payloads += 1;
                }
            }
        }
    }

    // 3. every other occurrence of a known value
    let pats = patterns(&secrets);
    for (to, from) in &mut bufs {
        replace_known(to, &pats, &mut sum);
        replace_known(from, &pats, &mut sum);
    }
    for (_, _, b) in &mut dgrams {
        replace_known(b, &pats, &mut sum);
    }

    // 4. back into the packets, then headers and checksums
    for (s, (to, from)) in streams.iter().zip(&bufs) {
        for (dir, buf) in [(Dir::ToScanner, to), (Dir::FromScanner, from)] {
            for pl in s.placements(dir) {
                let payload = &mut cap.packets[pl.pkt].data[pl.range.clone()];
                match pl.offset {
                    // bytes past the stream's end (behind a gap too large to fill) are blanked
                    Some(o) => {
                        let src = buf.data.get(o..).unwrap_or_default();
                        let n = payload.len().min(src.len());
                        payload[..n].copy_from_slice(&src[..n]);
                        if zero(&mut payload[n..]) && n == 0 {
                            sum.blanked_payloads += 1;
                        }
                    }
                    None => {
                        if zero(payload) {
                            sum.blanked_payloads += 1;
                        }
                    }
                }
            }
        }
    }
    for (i, range, b) in dgrams {
        cap.packets[i].data[range].copy_from_slice(&b.data);
    }
    for (p, _) in cap.packets.iter_mut().zip(&keep).filter(|(_, k)| **k) {
        for r in link_addresses(p.link, &p.data) {
            let m: [u8; 6] = p.data[r.clone()].try_into().expect("6 bytes");
            let ph = secrets.mac(m);
            if ph != m {
                p.data[r].copy_from_slice(&ph);
                sum.count(Kind::Mac);
            }
        }
        if let Some(ip) = ipv4(p) {
            for at in [ip.ip + 12, ip.ip + 16] {
                let a: [u8; 4] = p.data[at..at + 4].try_into().expect("4 bytes");
                let ph = secrets.ip(a);
                if ph != a {
                    p.data[at..at + 4].copy_from_slice(&ph);
                    sum.count(Kind::Ip);
                }
            }
            fix_checksums(p.link, &mut p.data, &mut sum);
        }
    }
    sum.macs = secrets.macs.len();
    sum.ips = secrets.ips.len();
    sum.ids = secrets.ids.len();
    sum.texts = secrets.texts.len();
    Ok((cap.to_bytes(|i| keep[i]), sum))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_values_are_replaced_by_key_with_the_same_length() {
        let mut s = Secrets::default();
        let mut sum = Summary::default();
        let text = br#"{"users":[{"name":"J\"o/x yz","icon_id":9,"host_id":"AABBCCDD00112233"}],"feed":"normal","tags":["a"],"host_address":"10.1.2.3"}tail"#;
        let mut data = text.to_vec();
        let end = redact_json(&mut data, &mut s, &mut sum);
        assert_eq!(&data[end..], b"tail", "the JSON ends before the tail");
        assert_eq!(data.len(), text.len());
        let v: serde_json::Value = serde_json::from_slice(&data[..end]).unwrap();
        // the raw text between the quotes (with its escape) is 9 bytes; the placeholder too
        assert_eq!(v["users"][0]["name"], "name1____");
        assert_eq!(v["users"][0]["icon_id"], 9);
        assert_eq!(v["users"][0]["host_id"], "EE00000000000001");
        assert_eq!(v["feed"], "normal");
        assert_eq!(v["tags"][0], "a");
        assert_ne!(v["host_address"], "10.1.2.3");
        assert_eq!(v["host_address"].as_str().unwrap().len(), 8);
        assert_eq!((sum.text_places, sum.id_places, sum.ip_places), (1, 1, 1));
    }

    #[test]
    fn ip_text_keeps_its_length() {
        assert_eq!(fit_ip([192, 0, 2, 1], 9), b"192.0.2.1");
        assert_eq!(fit_ip([192, 0, 2, 1], 11), b"192.0.2.001");
        assert_eq!(fit_ip([192, 0, 2, 1], 11).len(), 11);
        assert_eq!(fit_ip([192, 0, 2, 100], 8), b"0.0.0.00");
        let mut s = Secrets::default();
        // a placeholder whose text is as long as the original's
        for a in [[10, 0, 0, 25], [192, 168, 178, 20], [172, 16, 5, 3]] {
            let text = Ipv4Addr::from(a).to_string();
            let p = Ipv4Addr::from(s.ip(a)).to_string();
            assert_eq!(p.len(), text.len(), "{text} -> {p}");
        }
        assert_eq!(s.ip([255; 4]), [255; 4]);
        assert_eq!(s.ip([192, 168, 1, 255]), [192, 0, 2, 255]);
    }

    #[test]
    fn runs_keep_vendor_model_and_short_words() {
        let mut s = Secrets::default();
        let mut sum = Summary::default();
        let mut data =
            b"\x00FUJITSU ScanSnap iX1600 0M00\x01SN XY12345678\x02abc\x03      ".to_vec();
        redact_runs(&mut data, &mut s, &mut sum);
        assert!(data.starts_with(b"\x00FUJITSU ScanSnap iX1600 0M00\x01"));
        assert!(!data.windows(10).any(|w| w == b"XY12345678"));
        assert!(data.ends_with(b"\x02abc\x03      "));
        assert_eq!(sum.text_places, 1);
    }

    #[test]
    fn non_jpeg_images_become_zeros() {
        let mut img = b"RAW image bytes".to_vec();
        blank_image(&mut img);
        assert!(img.iter().all(|&b| b == 0));
    }

    fn contains(hay: &[u8], needle: &[u8]) -> bool {
        hay.windows(needle.len()).any(|w| w == needle)
    }

    #[test]
    fn discovery_reply_loses_addresses_mac_host_id_and_serial() {
        // made-up older VENS reply (132 bytes)
        let mut r = vec![0u8; 132];
        r[0..4].copy_from_slice(b"VENS");
        r[8..10].copy_from_slice(&6u16.to_be_bytes());
        r[16..20].copy_from_slice(&[10, 9, 8, 7]);
        r[20..24].copy_from_slice(&53218u32.to_be_bytes());
        r[24..28].copy_from_slice(&53219u32.to_be_bytes());
        r[28..34].copy_from_slice(&[0x00, 0x11, 0x22, 0x33, 0x44, 0x55]);
        r[40..56].copy_from_slice(b"iX500-A1BC234567");
        r[104..120].copy_from_slice(b"ScanSnap iX500  ");
        r[120..124].copy_from_slice(&[10, 9, 8, 6]);
        r[124..132].copy_from_slice(&[0xa1, 0xb2, 0xc3, 0xd4, 0xe5, 0xf6, 0x07, 0x18]);
        let out = redact_discovery(&r, Ipv4Addr::new(10, 9, 8, 7));
        assert_eq!(out.len(), r.len());
        assert_eq!(&out[0..16], &r[0..16], "tag and interface version stay");
        assert_eq!(&out[20..28], &r[20..28], "ports stay");
        assert_eq!(&out[104..120], &r[104..120], "the model stays");
        assert!(!contains(&out, &[10, 9, 8, 7]) && !contains(&out, &[10, 9, 8, 6]));
        assert!(!contains(&out, &r[28..34]), "MAC");
        assert!(!contains(&out, &r[124..132]), "host ID");
        assert!(!contains(&out, b"A1BC234567"), "serial in the device name");
        assert_eq!(&out[16..19], &[192, 0, 2], "documentation addresses");
    }

    #[test]
    fn ix2500_discovery_reply_loses_the_selected_computer_and_the_serial() {
        let selected = [
            0xC4, 0x1D, 0x7E, 0x93, 0x5A, 0x22, 0x40, 0x0B, 0x9F, 0x11, 0x6C, 0xE8, 0x31, 0x07,
            0xAD, 0x52,
        ];
        let r = lectoscan_proto::ix2500::discovery_reply(
            "Q7KX193PLM",
            [0x00, 0x11, 0x22, 0x33, 0x44, 0x66],
            Some(selected),
        );
        let out = redact_discovery(&r, Ipv4Addr::new(10, 9, 8, 5));
        assert_eq!(out.len(), 164);
        assert_eq!(&out[104..120], &r[104..120], "the model stays");
        assert_eq!(&out[144..148], &r[144..148], "occupancy and flags stay");
        assert!(!contains(&out, &selected), "the selected computer's ID");
        assert!(!contains(&out, b"Q7KX193PLM"), "serial");
        assert!(!contains(&out, &r[28..34]), "MAC");
    }

    #[test]
    fn unknown_discovery_reply_keeps_its_tag_and_loses_the_sender_address() {
        let mut r = b"Q9zz".to_vec();
        r.extend_from_slice(&[192, 168, 77, 3]);
        r.extend_from_slice(b" SERIAL0123456789 ");
        let out = redact_discovery(&r, Ipv4Addr::new(192, 168, 77, 3));
        assert_eq!(&out[..4], b"Q9zz");
        assert!(!contains(&out, &[192, 168, 77, 3]));
        assert!(!contains(&out, b"SERIAL0123456789"));
    }
}

#[cfg(test)]
mod vens_tests {
    use super::blank_vens_password;

    #[test]
    fn the_encoded_wifi_password_of_a_vens_registration_is_blanked() {
        let body =
            lectoscan_proto::ix500::registration_body(&lectoscan_proto::ix500::Registration {
                mode: lectoscan_proto::ix500::ReserveMode::Pc,
                interface_version: 6,
                host_ip: std::net::Ipv4Addr::new(192, 0, 2, 7),
                host_port: 55265,
                password: Some("7".into()),
                host_id: [0; 8],
                local_time: (2026, 12, 20, 12, 0, 0),
                tz_bias_s: 0,
            })
            .unwrap();
        let mut f = lectoscan_proto::ix500::client_frame(0x11, &body, [2, 0, 0, 0, 0, 1], [0; 4]);
        assert_eq!(&f[52..55], b"178");
        assert!(blank_vens_password(&mut f));
        assert_eq!(&f[52..56], b"000\0");
        // other frames stay as they are
        let mut ssnr = lectoscan_proto::frame::client_frame(0x11, &[0x31; 96], [0; 6], [0; 4]);
        assert!(!blank_vens_password(&mut ssnr));
        assert_eq!(ssnr[52], 0x31);
    }
}
