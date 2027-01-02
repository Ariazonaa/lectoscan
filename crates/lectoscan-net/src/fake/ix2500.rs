//! The test scanner as an iX2500: its HTTPS API on 127.0.0.1 with a made-up test certificate,
//! built from the requests and replies snapctl documents (`docs/protocol.md`, MIT, commit
//! `5153f31`; section numbers below are that document's). Two certificates are kept so a test can
//! make the scanner present another key ([`FakeHandle::ix2500_certificate`]).
//!
//! The two certificates and keys in this folder were made for these tests only (P-384,
//! self-signed, `O=Lectoscan test scanner`); they protect nothing.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use lectoscan_proto::ix2500::{self as api, zip};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::{JoinHandle, JoinSet};
use tokio::time::Instant;
use tokio_rustls::TlsAcceptor;

use super::{FakeHandle, Shared, lock};

/// The test certificates (DER) the fake can present.
pub const CERTIFICATES: [&[u8]; 2] = [
    include_bytes!("test-cert-a.der"),
    include_bytes!("test-cert-b.der"),
];
const KEYS: [&[u8]; 2] = [
    include_bytes!("test-key-a.der"),
    include_bytes!("test-key-b.der"),
];

/// The serial number the fake iX2500 names (made up).
pub const SERIAL: &str = "TEST000025";
/// The MAC the fake iX2500 names (locally administered, made up).
pub const MAC: [u8; 6] = [0x02, 0, 0, 0, 0, 0x25];

/// How the touch panel answers a pairing request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FakeApproval {
    /// The person taps "allow" after this many polls (default: 2).
    After(u32),
    /// The person taps "deny".
    Deny,
    /// The prompt runs out on the panel.
    Expire,
    /// Nobody answers.
    Never,
    /// Another approval is pending (`create` answers 500 with error code 1).
    Busy,
}

/// The iX2500 part of the fake's state.
pub(super) struct V2 {
    /// What `device-info` answers instead of the usual names.
    names: Option<Value>,
    cert: usize,
    approval: FakeApproval,
    polls: u32,
    /// `local_id` and challenge of the prompt on the panel.
    pending: Option<(String, Vec<u8>)>,
    cancelled: u32,
    /// Approved keys per `local_id`.
    keys: HashMap<String, String>,
    /// Open sessions: token to `local_id`.
    sessions: HashMap<String, String>,
    /// Sessions in which the connector registered (section 7.5).
    registered_in: HashSet<String>,
    next_token: u32,
    /// `local_id`s with a connector record, with the name registered.
    connectors: HashMap<String, String>,
    /// `profile.json` per `local_id`.
    profiles: HashMap<String, Value>,
    /// Profiles of other computers, counted for the scanner-wide total.
    other_profiles: u64,
    /// The computer selected on the panel.
    selected: Option<[u8; 16]>,
    /// Holder and function of the device lock.
    lock: Option<(String, u8)>,
    /// The last task registered.
    task: Option<Value>,
    /// A job runs (between `begin` and `end`): duplex, sheets fed in it.
    job: Option<(bool, u32)>,
    /// `notify` codes received.
    notified: Vec<i64>,
    /// Every request: `METHOD path mode`.
    calls: Vec<String>,
}

impl V2 {
    pub(super) fn new() -> V2 {
        V2 {
            names: None,
            cert: 0,
            approval: FakeApproval::After(2),
            polls: 0,
            pending: None,
            cancelled: 0,
            keys: HashMap::new(),
            sessions: HashMap::new(),
            registered_in: HashSet::new(),
            next_token: 1,
            connectors: HashMap::new(),
            profiles: HashMap::new(),
            other_profiles: 3,
            selected: None,
            lock: None,
            task: None,
            job: None,
            notified: Vec::new(),
            calls: Vec::new(),
        }
    }
}

impl V2 {
    /// The computer selected on the panel, for the discovery reply (section 2.2).
    pub(super) fn selected(&self) -> Option<[u8; 16]> {
        self.selected
    }
}

#[allow(deprecated)]
fn acceptors() -> [TlsAcceptor; 2] {
    let make = |i: usize| {
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let mut cfg = rustls::ServerConfig::builder_with_provider(provider)
            .with_protocol_versions(&[&rustls::version::TLS13, &rustls::version::TLS12])
            .expect("ring supports TLS 1.2 and 1.3")
            .with_no_client_auth()
            .with_single_cert(
                vec![CertificateDer::from(CERTIFICATES[i].to_vec())],
                PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(KEYS[i].to_vec())),
            )
            .expect("test certificate");
        cfg.alpn_protocols = vec![b"http/1.1".to_vec()];
        TlsAcceptor::from(Arc::new(cfg))
    };
    [make(0), make(1)]
}

/// Serves the API on `l`.
pub(super) fn serve(l: TcpListener, st: Shared) -> JoinHandle<()> {
    let acceptors = acceptors();
    tokio::spawn(async move {
        let mut conns = JoinSet::new();
        while let Ok((s, _)) = l.accept().await {
            let _ = s.set_nodelay(true);
            let cert = lock(&st).v2.cert;
            conns.spawn(conn(acceptors[cert].clone(), s, st.clone()));
        }
    })
}

/// One parsed request.
struct Req {
    method: String,
    path: String,
    query: HashMap<String, String>,
    token: Option<String>,
    body: Vec<u8>,
}

async fn read_request(s: &mut tokio_rustls::server::TlsStream<TcpStream>) -> Option<Req> {
    let mut buf = Vec::new();
    let mut chunk = vec![0u8; 64 * 1024];
    let (head_end, len) = loop {
        let n = s.read(&mut chunk).await.ok().filter(|&n| n > 0)?;
        buf.extend_from_slice(&chunk[..n]);
        if let Some(end) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            let text = String::from_utf8_lossy(&buf[..end]).into_owned();
            let len = text
                .lines()
                .filter_map(|l| l.split_once(':'))
                .find(|(k, _)| k.trim().eq_ignore_ascii_case("content-length"))
                .and_then(|(_, v)| v.trim().parse::<usize>().ok())
                .unwrap_or(0);
            break (end, len);
        }
        if buf.len() > 1 << 20 {
            return None;
        }
    };
    while buf.len() < head_end + 4 + len {
        let n = s.read(&mut chunk).await.ok().filter(|&n| n > 0)?;
        buf.extend_from_slice(&chunk[..n]);
    }
    let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
    let mut lines = head.split("\r\n");
    let mut first = lines.next()?.split(' ');
    let method = first.next()?.to_owned();
    let target = first.next()?;
    let (path, q) = target.split_once('?').unwrap_or((target, ""));
    let query = q
        .split('&')
        .filter_map(|kv| kv.split_once('='))
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect();
    let token = lines
        .filter_map(|l| l.split_once(':'))
        .find(|(k, _)| k.trim().eq_ignore_ascii_case("authorization"))
        .and_then(|(_, v)| v.trim().strip_prefix("Bearer ").map(str::to_owned));
    Some(Req {
        method,
        path: path.to_owned(),
        query,
        token,
        body: buf[head_end + 4..head_end + 4 + len].to_vec(),
    })
}

async fn conn(acceptor: TlsAcceptor, s: TcpStream, st: Shared) {
    let Ok(mut tls) = acceptor.accept(s).await else {
        return;
    };
    let Some(req) = read_request(&mut tls).await else {
        return;
    };
    let delay = lock(&st).feed_delay;
    if req.path.ends_with("images/info")
        && let Some(d) = delay
    {
        tokio::time::sleep(d).await;
    }
    // as `stall_on` for the other models: a feed is `images/info` here, a READ `images`
    let op = match req.path.rsplit_once("scan-control/") {
        Some((_, "images/info")) => Some(0xE0),
        Some((_, "images")) => Some(0x28),
        _ => None,
    };
    while op.is_some() && lock(&st).stall == op {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let (status, ctype, body) = answer(&st, &req);
    let reason = if status == 200 { "OK" } else { "Error" };
    let mut out = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    )
    .into_bytes();
    out.extend_from_slice(&body);
    let _ = tls.write_all(&out).await;
    let _ = tls.shutdown().await;
}

type Answer = (u16, &'static str, Vec<u8>);

fn ok(v: Value) -> Answer {
    (200, "application/json", v.to_string().into_bytes())
}

/// An RFC 7807 error (section 4.2).
fn problem(status: u16, title: &str, code: i64, mode: &str) -> Answer {
    let v = json!({"error_code": code, "instance": "", "mode": mode, "status": status,
        "title": title, "type": "about:blank"});
    (
        status,
        "application/problem+json",
        v.to_string().into_bytes(),
    )
}

fn hex_id(s: &str) -> Option<[u8; 16]> {
    if s.len() != 32 || s.bytes().any(|b| b.is_ascii_lowercase()) {
        return None; // section 6.1: a lower-case local_id is refused
    }
    api::from_hex(s)?.try_into().ok()
}

/// The 48-byte hardware status now (section 5.2).
fn hardware_status(g: &mut super::State) -> Vec<u8> {
    let mut b = vec![0u8; api::STATUS_LEN];
    if g.pages == 0 {
        b[3] |= 0x80;
    }
    if let Some(at) = g.button_at {
        let now = Instant::now();
        if now >= at && now < at + Duration::from_millis(1500) {
            b[4] |= 0x01;
        }
    }
    if g.v2.lock.is_some() {
        b[19] |= 0x80;
    }
    if let Some(sel) = g.v2.selected {
        b[24..40].copy_from_slice(&sel);
    }
    b[12] = 0x04;
    b[13] = 0x09;
    b[16] = 0x80;
    b
}

/// A JPEG for `sheet`'s side: the loaded images cycled, else a stub with a frame header.
fn page(g: &super::State, sheet: u32, back: bool) -> Vec<u8> {
    let side = u8::from(back);
    let tag = g.tag_pages.then(|| super::page_tag(sheet, side));
    let mut d = if g.images.is_empty() {
        let (w, h) = g.image_size;
        let mut d = vec![0xff, 0xd8, 0xff, 0xc0, 0x00, 0x11, 0x08];
        d.extend_from_slice(&(h as u16).to_be_bytes());
        d.extend_from_slice(&(w as u16).to_be_bytes());
        d.extend_from_slice(&[3, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1]);
        d.extend_from_slice(&[0x11; 32]);
        d.extend_from_slice(&[0xff, 0xd9]);
        d
    } else {
        let i = ((sheet.saturating_sub(1) as usize) * 2 + usize::from(side)) % g.images.len();
        g.images[i].clone()
    };
    if let Some(tag) = tag {
        d.splice(2..2, tag);
    }
    d
}

fn answer(st: &Shared, req: &Req) -> Answer {
    let body: Value = serde_json::from_slice(&req.body).unwrap_or(Value::Null);
    let mode = body["mode"].as_str().unwrap_or_default().to_owned();
    let mut g = lock(st);
    let rel = req
        .path
        .strip_prefix(api::BASE)
        .unwrap_or(&req.path)
        .to_owned();
    g.v2.calls
        .push(format!("{} {rel} {mode}", req.method).trim_end().to_owned());
    let qlid = req.query.get("local_id").cloned().unwrap_or_default();
    let blid = body["parameters"]["connector_id"]["local_id"]
        .as_str()
        .or_else(|| body["parameters"]["occupier_info"]["local_id"].as_str())
        .or_else(|| body["parameters"]["connector_info"]["connector_id"]["local_id"].as_str())
        .unwrap_or_default()
        .to_owned();
    // sessions (section 6.3)
    let session = req
        .token
        .as_ref()
        .and_then(|t| g.v2.sessions.get(t).cloned());
    let needs_session = !matches!(
        (req.method.as_str(), rel.as_str()),
        ("GET", "device-info")
            | ("GET", "device-info/hardware-status")
            | ("GET", "session/auth-info")
            | ("POST", "session/auth-info/")
    ) && !(rel == "session/" && mode == "create");
    if needs_session && session.is_none() {
        return problem(401, "no_session", 0, &mode);
    }
    let lid = session.clone().unwrap_or_default();
    match (req.method.as_str(), rel.as_str()) {
        ("GET", "device-info") if g.v2.names.is_some() => {
            ok(g.v2.names.clone().unwrap_or_default())
        }
        ("GET", "device-info") => ok(json!({"parsed": {
            "inquiry": {"vendor": "RICOH", "product": "ScanSnap iX2500", "revision": "0W00"},
            "firm_version": {"main_version": "0W00"},
            "system": {"scanner_name": format!("iX2500-{SERIAL}"), "notification_if_port": 53220}}})),
        ("GET", "device-info/hardware-status") => {
            if hex_id(&qlid).is_none() {
                return problem(400, "invalid_parameter", -1, "");
            }
            let hw = hardware_status(&mut g);
            ok(json!({"hardware_status": {"data_type00": hw}}))
        }
        ("POST", "session/auth-info/") if mode == "create" => {
            if hex_id(&blid).is_none() {
                return problem(400, "invalid_parameter", -1, &mode);
            }
            if g.v2.approval == FakeApproval::Busy {
                return problem(500, "internal_error", 1, &mode);
            }
            let challenge: Vec<u8> =
                Sha256::digest(format!("{blid}{}", g.v2.polls).as_bytes())[..16].to_vec();
            g.v2.pending = Some((blid, challenge.clone()));
            g.v2.polls = 0;
            ok(json!({"challenge": api::lower_hex(&challenge)}))
        }
        ("POST", "session/auth-info/") if mode == "cancel" => {
            g.v2.pending = None;
            g.v2.cancelled += 1;
            ok(Value::Null)
        }
        ("GET", "session/auth-info") => {
            let Some((plid, challenge)) = g.v2.pending.clone() else {
                return problem(400, "invalid_parameter", 0, "");
            };
            let mut input = hex_id(&plid).map(|b| b.to_vec()).unwrap_or_default();
            input.extend_from_slice(&challenge);
            let want = api::lower_hex(&Sha256::digest(&input));
            if plid != qlid || req.query.get("response") != Some(&want) {
                return problem(400, "invalid_parameter", 0, "");
            }
            g.v2.polls += 1;
            let polls = g.v2.polls;
            let status = match g.v2.approval {
                FakeApproval::After(n) if polls > n => 0,
                FakeApproval::Deny => 1,
                FakeApproval::Expire => 2,
                _ => 4097,
            };
            if status == 0 {
                let key = format!("FAKEKEY{}", g.v2.keys.len() + 1);
                g.v2.keys.insert(plid, key.clone());
                g.v2.pending = None;
                return ok(json!({"auth_info": {"status": 0, "data": key}}));
            }
            ok(json!({"auth_info": {"status": status, "data": ""}}))
        }
        ("POST", "session/") if mode == "create" => {
            let p = &body["parameters"];
            let key = p["password"].as_str().unwrap_or_default();
            if p["timeout_minute"] != 1 || g.v2.keys.get(&blid).map(String::as_str) != Some(key) {
                return problem(400, "invalid_parameter", 0, &mode);
            }
            let token = format!("FAKESESSION{}", g.v2.next_token);
            g.v2.next_token += 1;
            g.v2.sessions.insert(token.clone(), blid);
            ok(json!({"session_id": token}))
        }
        ("POST", "session/") if mode == "delete" => {
            if let Some(t) = &req.token {
                g.v2.sessions.remove(t);
                g.v2.registered_in.remove(t);
            }
            ok(Value::Null)
        }
        ("GET", "init-function/connector-info") => {
            ok(json!({"result_code": i32::from(g.v2.connectors.contains_key(&qlid))}))
        }
        ("POST", "init-function/connector-info/") if mode == "register" => {
            let info = &body["parameters"]["connector_info"];
            if !info["address_info"]["notification_port"].is_string() {
                return problem(400, "invalid_parameter", -1, &mode);
            }
            let name = info["connector_name"]
                .as_str()
                .unwrap_or_default()
                .to_owned();
            g.v2.connectors.insert(blid, name);
            if let Some(t) = &req.token {
                g.v2.registered_in.insert(t.clone());
            }
            ok(Value::Null)
        }
        ("GET", "profiles") => {
            if hex_id(&qlid).is_none() {
                return problem(400, "invalid_parameter", -1, "");
            }
            let total = g.v2.other_profiles + g.v2.profiles.values().map(count).sum::<u64>();
            match g.v2.profiles.get(&qlid) {
                Some(p) => {
                    let mine = count(p);
                    let files = [
                        zip::Entry {
                            name: "profile.json".into(),
                            data: p.to_string().into_bytes(),
                        },
                        zip::Entry {
                            name: "info.json".into(),
                            data: json!({"total_number": total, "specific_number": mine,
                                "lcd_edit_state": 0})
                            .to_string()
                            .into_bytes(),
                        },
                    ];
                    let z = zip::write(&files, zip::DosTime::new(2026, 1, 1, 0, 0, 0))
                        .unwrap_or_default();
                    (200, "application/octet-stream", z)
                }
                None => {
                    let v = json!({"error_code": 1, "extension": {"specific_number": 0,
                        "specific_version": 10, "total_number": total}, "instance": "",
                        "mode": "", "status": 500, "title": "internal_error",
                        "type": "about:blank"});
                    (500, "application/problem+json", v.to_string().into_bytes())
                }
            }
        }
        ("POST", "profiles/") => {
            let Some((json_part, z)) = api::split_multipart(&req.body) else {
                return problem(400, "invalid_parameter", -1, "");
            };
            let owner = json_part["parameters"]["connector_id"]["local_id"]
                .as_str()
                .unwrap_or_default()
                .to_owned();
            let registered = req
                .token
                .as_ref()
                .is_some_and(|t| g.v2.registered_in.contains(t));
            if !registered || owner != lid {
                return problem(500, "internal_error", api::NOT_PERMITTED, "apply");
            }
            let Ok(files) = zip::read(z) else {
                return problem(400, "invalid_parameter", -1, "apply");
            };
            let Some(profile) = files
                .iter()
                .find(|f| f.name == "profile.json")
                .and_then(|f| serde_json::from_slice::<Value>(&f.data).ok())
            else {
                return problem(400, "invalid_parameter", -1, "apply");
            };
            let list = profile["profiles"].as_array().cloned().unwrap_or_default();
            if list.iter().any(|p| !folder_shape_ok(p)) {
                return problem(400, "invalid_parameter", -1, "apply");
            }
            let before = g.v2.profiles.get(&owner).map_or(0, count);
            let total = g.v2.other_profiles + g.v2.profiles.values().map(count).sum::<u64>();
            if total - before + list.len() as u64 > api::MAX_PROFILES {
                // "too many profiles" (section 12.1)
                return problem(500, "internal_error", 3, "apply");
            }
            g.v2.profiles.insert(owner, profile);
            ok(Value::Null)
        }
        ("POST", "init-function/device/") if mode == "lock" => {
            let f = body["parameters"]["occupier_info"]["function_type"]
                .as_u64()
                .unwrap_or(0) as u8;
            let ours = hex_id(&blid);
            // section 8.2: no scan lock while another computer is selected on the panel
            if f == api::LOCK_SCAN && g.v2.selected.is_some_and(|s| Some(s) != ours) {
                return problem(500, "internal_error", api::NOT_PERMITTED, &mode);
            }
            if g.v2.lock.as_ref().is_some_and(|(h, _)| *h != blid) {
                return problem(500, "internal_error", api::NOT_PERMITTED, &mode);
            }
            g.v2.lock = Some((blid, f));
            ok(Value::Null)
        }
        ("POST", "init-function/device/") => ok(Value::Null),
        ("POST", "term-function/device/") if mode == "unlock" => {
            if g.v2.lock.as_ref().is_some_and(|(h, _)| *h == blid) {
                g.v2.lock = None;
            }
            ok(Value::Null)
        }
        ("POST", "scan-control/task/") if mode == "register" => {
            if g.v2.lock.as_ref() != Some(&(lid.clone(), api::LOCK_SCAN)) {
                return problem(500, "internal_error", api::NOT_PERMITTED, &mode);
            }
            g.v2.task = Some(body["parameters"]["task"].clone());
            ok(Value::Null)
        }
        ("POST", "scan-control/") if mode == "begin" => {
            let Some(task) = g.v2.task.clone() else {
                return problem(500, "internal_error", 0, &mode);
            };
            if g.pages == 0 {
                return ok(json!({"detected": "038003"}));
            }
            let duplex = task["streams"]["set_window"]["data"]
                .as_array()
                .is_some_and(|w| w.len() == 2);
            g.v2.job = Some((duplex, 0));
            ok(json!({"detected": "success"}))
        }
        ("POST", "scan-control/") if mode == "notify" => {
            let code = body["parameters"]["notify_data"]["error_code"]
                .as_i64()
                .unwrap_or(0);
            g.v2.notified.push(code);
            ok(Value::Null)
        }
        ("POST", "scan-control/") if mode == "end" => {
            g.v2.job = None;
            g.v2.task = None;
            g.button_at = None;
            if g.pages == 0 && !g.refill.is_empty() {
                // the person puts new paper in after the scan (see FakeHandle::refill)
                g.pages = g.refill[g.refill_next % g.refill.len()];
                g.refill_next += 1;
            }
            ok(Value::Null)
        }
        ("POST", "scan-control/") => ok(Value::Null),
        ("GET", "scan-control/images/info") => images_info(&mut g, req),
        ("GET", "scan-control/images") => {
            let Some((duplex, _)) = g.v2.job else {
                return problem(500, "internal_error", 0, "");
            };
            let block: u32 = req
                .query
                .get("image_block_num")
                .and_then(|b| b.parse().ok())
                .unwrap_or(0);
            if block == 0 {
                return problem(400, "invalid_parameter", -1, "");
            }
            let (sheet, back) = if duplex {
                (block.div_ceil(2), block.is_multiple_of(2))
            } else {
                (block, false)
            };
            // sheets are counted since the fake started, as the iX1600's tags are
            let fed = g.sheets_fed;
            let first = fed + 1 - g.v2.job.map_or(0, |j| j.1);
            let jpeg = page(&g, first + sheet - 1, back);
            (200, "image/jpeg", jpeg)
        }
        ("POST", "scan-control/images/") => ok(Value::Null),
        _ => problem(404, "not_found", 0, &mode),
    }
}

/// `images/info` for one block: feeds the next sheet when it is asked for the first time
/// (sections 9.2 and 11.1).
fn images_info(g: &mut super::State, req: &Req) -> Answer {
    let Some((duplex, fed_in_job)) = g.v2.job else {
        return problem(500, "internal_error", 0, "");
    };
    let block: u32 = req
        .query
        .get("image_block_num")
        .and_then(|b| b.parse().ok())
        .unwrap_or(0);
    let asked_duplex = req.query.get("mode").map(String::as_str) == Some("duplex");
    if block == 0 || asked_duplex != duplex {
        return problem(400, "invalid_parameter", -1, "");
    }
    let sheet = if duplex { block.div_ceil(2) } else { block };
    if sheet > fed_in_job + 1 || sheet == 0 {
        return problem(500, "internal_error", 1, "");
    }
    if sheet == fed_in_job + 1 {
        if g.pages == 0 {
            return ok(json!({"metadata": [{"address": {"source": "front"},
                "other_info": {"end_of_scan": "true", "detected": "038003"}}]}));
        }
        g.sheets_fed += 1;
        if g.jam_sheet == Some(g.sheets_fed) {
            g.jam_sheet = None;
            g.sheets_fed -= 1;
            return ok(json!({"metadata": [{"address": {"source": "front"},
                "other_info": {"end_of_scan": "true", "detected": "038001"}}]}));
        }
        g.pages -= 1;
        for c in &mut g.counters {
            *c += 1;
        }
        g.v2.job = Some((duplex, fed_in_job + 1));
    }
    let end = if g.pages == 0 { "true" } else { "false" };
    let entry = |source: &str, end: &str| {
        json!({"address": {"source": source, "uri": ""},
            "other_info": {"end_of_scan": end, "detected": "success"}})
    };
    let metadata = if duplex {
        vec![entry("front", "false"), entry("back", end)]
    } else {
        vec![entry("front", end)]
    };
    ok(json!({ "metadata": metadata }))
}

impl FakeHandle {
    /// iX2500: the certificate (0 or 1) the fake presents from the next connection on, as a
    /// reset or replaced scanner would present another key.
    pub fn ix2500_certificate(&self, n: usize) {
        lock(&self.state).v2.cert = n.min(1);
    }
    /// iX2500: `device-info` answers this from now on.
    pub fn ix2500_names(&self, reply: Value) {
        lock(&self.state).v2.names = Some(reply);
    }
    /// iX2500: how the touch panel answers the next pairing request.
    pub fn ix2500_approval(&self, a: FakeApproval) {
        lock(&self.state).v2.approval = a;
    }
    /// iX2500: the person selects this `local_id` (upper-case hex) on the panel; `None`
    /// selects no computer.
    pub fn ix2500_select(&self, local_id: Option<&str>) {
        let id = local_id.and_then(|l| api::from_hex(l)?.try_into().ok());
        lock(&self.state).v2.selected = id;
    }
    /// iX2500: the `local_id` selected on the panel now, upper-case hex.
    pub fn ix2500_selected(&self) -> Option<String> {
        lock(&self.state).v2.selected.map(|s| api::upper_hex(&s))
    }
    /// iX2500: every request so far, as `METHOD path mode` (path below `/api/v2/`).
    pub fn ix2500_calls(&self) -> Vec<String> {
        lock(&self.state).v2.calls.clone()
    }
    /// iX2500: the `profile.json` this `local_id` uploaded, if any.
    pub fn ix2500_profiles(&self, local_id: &str) -> Option<Value> {
        lock(&self.state).v2.profiles.get(local_id).cloned()
    }
    /// iX2500: the connector name this `local_id` registered, if any.
    pub fn ix2500_connector(&self, local_id: &str) -> Option<String> {
        lock(&self.state).v2.connectors.get(local_id).cloned()
    }
    /// iX2500: the last scan task registered while the job runs.
    pub fn ix2500_task(&self) -> Option<Value> {
        lock(&self.state).v2.task.clone()
    }
    /// iX2500: who holds the device lock and for what (1 scan, 2 settings).
    pub fn ix2500_lock(&self) -> Option<(String, u8)> {
        lock(&self.state).v2.lock.clone()
    }
    /// iX2500: the `notify` error codes received.
    pub fn ix2500_notified(&self) -> Vec<i64> {
        lock(&self.state).v2.notified.clone()
    }
    /// iX2500: approval prompts withdrawn.
    pub fn ix2500_cancelled(&self) -> u32 {
        lock(&self.state).v2.cancelled
    }
    /// iX2500: the scanner forgets every session, as after its one-minute timeout.
    pub fn ix2500_drop_sessions(&self) {
        let mut g = lock(&self.state);
        g.v2.sessions.clear();
        g.v2.registered_in.clear();
    }
    /// iX2500: the scanner forgets every approved key (as a factory reset might).
    pub fn ix2500_forget_keys(&self) {
        lock(&self.state).v2.keys.clear();
    }
    /// iX2500: profiles of other computers counted in the scanner-wide total (default 3).
    pub fn ix2500_other_profiles(&self, n: u64) {
        lock(&self.state).v2.other_profiles = n;
    }
    /// iX2500: keeps only the first profile of this `local_id`, as when the panel's owner deleted
    /// the others on the touch panel.
    pub fn ix2500_forget_profiles(&self, local_id: &str) {
        let mut g = lock(&self.state);
        if let Some(p) = g.v2.profiles.get_mut(local_id)
            && let Some(list) = p["profiles"].as_array_mut()
        {
            list.truncate(1);
        }
    }
}

/// The profiles in an uploaded `profile.json`.
fn count(profile_json: &Value) -> u64 {
    profile_json["profiles"]
        .as_array()
        .map_or(0, |a| a.len() as u64)
}

/// A folder profile (`prof_type` 3) in the iX2500's shape: one `temporary_scan_info` object and
/// `isAuthUser`, not the iX1600's `scan_info` array and `isRequestAuth`. Other profiles pass.
fn folder_shape_ok(p: &Value) -> bool {
    if p["prof_type"] != 3 {
        return true;
    }
    let info = &p["network_folder_info"];
    p["temporary_scan_info"].is_object()
        && p.get("scan_info").is_none()
        && info["isAuthUser"].is_i64()
        && info.get("isRequestAuth").is_none()
        && info["server_host"].as_str().is_some_and(|s| !s.is_empty())
        && info["folder_path"]
            .as_str()
            .is_some_and(|s| s.starts_with('/'))
}
