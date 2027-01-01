//! The test scanner as an iX500 or iX100: the older `VENS` dialect on the same control, scan and
//! discovery ports, built from the bytes scansnack documents (`docs/protocol-ix500.md` and the
//! iX100 write-up of pull request #31, MIT) and AirScap's registration of the Connect
//! Application. Serial numbers, MACs and host IDs are made up.
//!
//! What it checks: the `VENS` magic, the registration's password (the factory one is the last
//! four digits of the serial), the host ID against its host table (`-7`; the iX100 takes any, as
//! hgjazhgj's driver makes one up), `-4` while "another computer" holds it, scan frames only from
//! the MAC that registered (others are hung up on, as scansnack saw live), the iX500's image
//! indices (0, 2, 4 ... and one more for the back), the iX100's single side. The Scan button and
//! power off/on arrive as UDP notices to the registered host's port (three copies, 50 ms apart
//! instead of the real 0.5 s).

use std::net::{Ipv4Addr, SocketAddrV4};
use std::time::Duration;

use lectoscan_proto::ix500::{
    self as vens, CMD_NAME, CMD_REGISTER, CMD_RELEASE, CMD_STATE, EVENT_BUTTON, EVENT_POWER_OFF,
    REG_IN_USE, REG_NO_PASSWORD, REG_OK, REG_UNKNOWN_HOST, REG_WRONG_PASSWORD, Registered,
    ReserveMode, Variant,
};
use lectoscan_proto::model::{IX100, IX500};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use super::{
    DOUBLE_FEED_SENSE, EOM_SENSE, FEEDER_EMPTY_SENSE, FakeHandle, FakeModel, INVALID_SENSE,
    JAM_SENSE, ScanConnGuard, Shared, State, lock, page_tag,
};
use crate::Endpoint;

/// The serial number of the fake iX500 (factory password `0005`).
pub const SERIAL_IX500: &str = "TEST000005";
/// The serial number of the fake iX100 (factory password `0010`).
pub const SERIAL_IX100: &str = "TEST000010";
/// The host ID ScanSnap Home registered on the fake iX500 over USB (made up): in its host table
/// and named in its search reply.
pub const SETUP_HOST_ID: [u8; 8] = [0x0a, 0x11, 0x22, 0x33, 0x44, 0x55, 0, 0];
/// The address of the computer the fake names as registered before anyone registers.
pub const SETUP_HOST_IP: Ipv4Addr = Ipv4Addr::new(192, 0, 2, 9);

/// The iX500/iX100 part of the fake's state.
pub(super) struct V1 {
    /// The scanner's Wi-Fi password; `None`: it has none.
    password: Option<String>,
    /// Host IDs ScanSnap Home's USB set-up wrote; `None`: any host ID is taken (iX100).
    hosts: Option<Vec<[u8; 8]>>,
    /// Whether the Connect Application's registration (no host ID) is accepted.
    connect_ok: bool,
    /// The status a registration with an unknown host ID gets.
    unknown: i32,
    /// Another computer holds the scanner: every registration gets `-4`.
    busy: bool,
    /// Whether the search reply names the host ID of [`SETUP_HOST_ID`] while nobody is
    /// registered.
    announce_setup: bool,
    /// The current registration: the MAC of its frame and what it said.
    current: Option<([u8; 6], Registered)>,
    /// Every registration attempt with the status it got.
    attempts: Vec<(Registered, i32)>,
    /// Releases (`0x12`) received.
    releases: u32,
    /// Notices sent so far (their counter).
    counter: u8,
    /// Scan frames with another MAC than the registered one.
    foreign: u32,
    /// The resolution of the last `E9` block.
    dpi: u16,
    /// The status shows the Scan button as pressed.
    switch: bool,
}

impl V1 {
    pub(super) fn new() -> V1 {
        V1 {
            password: Some("0005".into()),
            hosts: Some(vec![SETUP_HOST_ID]),
            connect_ok: true,
            unknown: REG_UNKNOWN_HOST,
            busy: false,
            announce_setup: true,
            current: None,
            attempts: Vec::new(),
            releases: 0,
            counter: 0,
            foreign: 0,
            dpi: 300,
            switch: false,
        }
    }

    /// The defaults of `model`: the iX500 knows ScanSnap Home's host ID, the iX100 any.
    pub(super) fn reset_for(&mut self, model: FakeModel) {
        *self = V1::new();
        if model == FakeModel::Ix100 {
            self.password = Some("0010".into());
            self.hosts = None;
        }
    }
}

fn variant(model: FakeModel) -> Variant {
    if model == FakeModel::Ix100 {
        Variant::Ix100
    } else {
        Variant::Ix500
    }
}

/// The 132-byte search reply, or the 12-byte keep-alive answer for a probe with seq 1.
pub(super) fn discovery_reply(st: &State, ep: &Endpoint, probe: &[u8]) -> Vec<u8> {
    if probe.get(4..8) == Some(&[0, 0, 0, 1]) {
        // scansnack protocol-ix500.md: each keep-alive probe is answered `VENS 8001 0000 0000`
        let mut r = b"VENS".to_vec();
        r.extend_from_slice(&[0x80, 0x01, 0, 0, 0, 0, 0, 0]);
        return r;
    }
    let (model, name, last) = match st.model {
        FakeModel::Ix100 => (&IX100, "iX100-TEST000010", 0x10),
        _ => (&IX500, "iX500-TEST000005", 0x05),
    };
    let registered = match &st.v1.current {
        Some((_, r)) if r.mode == ReserveMode::Pc => Some((r.host.0, r.host_id)),
        Some((_, r)) => Some((r.host.0, [0; 8])),
        None => st
            .v1
            .announce_setup
            .then_some((SETUP_HOST_IP, SETUP_HOST_ID)),
    };
    vens::announce_reply(
        model,
        name,
        6,
        ep.ip,
        (ep.scan_port, ep.control_port),
        [0x02, 0, 0, 0, 0, last],
        if st.v1.current.is_some() { 4 } else { 1 },
        registered,
    )
}

async fn read_frame(s: &mut TcpStream, r: &mut vens::FrameReader) -> Option<Vec<u8>> {
    let mut buf = vec![0u8; 65536];
    loop {
        match r.next_frame() {
            Ok(Some(f)) => return Some(f),
            Ok(None) => {}
            Err(_) => return None,
        }
        let n = s.read(&mut buf).await.ok().filter(|&n| n > 0)?;
        r.push(&buf[..n]);
    }
}

fn greeting() -> Vec<u8> {
    vens::server_frame(0, &[])
}

/// The status a registration gets.
fn judge(v1: &V1, r: &Registered) -> i32 {
    if v1.busy {
        return REG_IN_USE;
    }
    match (&v1.password, &r.password) {
        (Some(_), None) => return REG_NO_PASSWORD,
        (Some(want), Some(got)) if want != got => return REG_WRONG_PASSWORD,
        _ => {}
    }
    let known = match r.mode {
        ReserveMode::Connect => v1.connect_ok,
        ReserveMode::Pc => v1.hosts.as_ref().is_none_or(|h| h.contains(&r.host_id)),
    };
    if known { REG_OK } else { v1.unknown }
}

pub(super) async fn control_conn(mut s: TcpStream, st: Shared) {
    if s.write_all(&greeting()).await.is_err() {
        return;
    }
    let mut r = vens::FrameReader::default();
    let Some(f) = read_frame(&mut s, &mut r).await else {
        return;
    };
    if f.len() < 32 {
        return;
    }
    let cmd = u32::from_be_bytes([f[8], f[9], f[10], f[11]]);
    let mac: [u8; 6] = f[16..22].try_into().unwrap_or_default();
    let model = {
        let mut g = lock(&st);
        g.frames.push((false, f.clone()));
        g.control_cmds.push((cmd, None));
        g.model
    };
    let reply = match cmd {
        CMD_REGISTER => {
            let Some(reg) = vens::parse_registration(&f) else {
                return;
            };
            let mut g = lock(&st);
            let status = judge(&g.v1, &reg);
            if status == REG_OK {
                g.v1.current = Some((mac, reg.clone()));
                g.host = Some(SocketAddrV4::new(reg.host.0, reg.host.1));
            }
            g.v1.attempts.push((reg, status));
            vens::registration_reply(status)
        }
        CMD_RELEASE => {
            let mut g = lock(&st);
            g.v1.releases += 1;
            if g.v1.current.as_ref().is_some_and(|(m, _)| *m == mac) {
                g.v1.current = None;
                g.host = None;
            }
            vens::server_frame(0, &[])
        }
        CMD_NAME => {
            let name: &[u8] = if model == FakeModel::Ix100 {
                b"iX100-TEST000010"
            } else {
                b"iX500-TEST000005"
            };
            let mut body = [0u8; 64];
            body[..name.len()].copy_from_slice(name);
            vens::server_frame(0, &body)
        }
        CMD_STATE => vens::server_frame(0, &3u32.to_be_bytes()),
        _ => return,
    };
    let _ = s.write_all(&reply).await;
}

pub(super) async fn scan_conn(mut s: TcpStream, st: Shared) {
    let _guard = ScanConnGuard::new(&st);
    if s.write_all(&greeting()).await.is_err() {
        return;
    }
    let mut r = vens::FrameReader::default();
    while let Some(f) = read_frame(&mut s, &mut r).await {
        if f.len() < 48 {
            continue;
        }
        let mac: [u8; 6] = f[16..22].try_into().unwrap_or_default();
        let word = |o: usize| u32::from_be_bytes([f[o], f[o + 1], f[o + 2], f[o + 3]]) as usize;
        let (cdb_len, in_len) = (word(32).min(16), word(36));
        let cdb = f[48..(48 + cdb_len).min(f.len())].to_vec();
        let (answer, delay) = {
            let mut g = lock(&st);
            g.frames.push((true, f.clone()));
            // scansnack: frames of another MAC than the registered one get the connection closed
            if g.v1.current.as_ref().is_none_or(|(m, _)| *m != mac) {
                g.v1.foreign += 1;
                return;
            }
            if cdb.first() == Some(&0xD4) {
                g.mode_block = f.get(64..).map(<[u8]>::to_vec);
            }
            if cdb.first() == Some(&0xE9)
                && let Some(b) = f.get(64..66)
            {
                g.v1.dpi = u16::from_be_bytes([b[0], b[1]]);
            }
            let delay = g.feed_delay.filter(|_| cdb.first() == Some(&0xE0));
            (scsi(&mut g, &cdb, in_len), delay)
        };
        let Some((status, data)) = answer else {
            continue;
        };
        if let Some(d) = delay {
            tokio::time::sleep(d).await;
        }
        let mut body = vec![0u8; 24];
        body.extend_from_slice(&data);
        if s.write_all(&vens::server_frame(status, &body))
            .await
            .is_err()
        {
            return;
        }
    }
}

/// A stub JPEG part: the start markers on the first chunk, filler, the end marker on the last.
fn stub(chunk: u8, last: bool, tag: Option<Vec<u8>>) -> Vec<u8> {
    let mut d = Vec::new();
    if chunk == 0 {
        d.extend_from_slice(&[0xff, 0xd8, 0xff, 0xe0]);
        if let Some(tag) = tag {
            d.extend_from_slice(&tag);
        }
    }
    d.extend_from_slice(&[0x11 + chunk; 32]);
    if last {
        d.extend_from_slice(&[0xff, 0xd9]);
    }
    d
}

fn scsi(st: &mut State, cdb: &[u8], in_len: usize) -> Option<(u32, Vec<u8>)> {
    let op = *cdb.first()?;
    st.cdbs.push(cdb.to_vec());
    let v = variant(st.model);
    if st.stall == Some(op) {
        return None;
    }
    if let Some((prefix, sense)) = &st.fail
        && cdb.starts_with(prefix)
    {
        st.pending_sense = Some(sense.to_vec());
        return Some((2, vec![]));
    }
    Some(match op {
        0xC2 => {
            let mut d = vec![0u8; in_len.max(15)];
            if st.pages == 0 {
                d[3] = 0x80;
            }
            if st.double_feed {
                d[6] |= 0x01;
            }
            if st.v1.switch {
                d[4] |= 0x01;
            }
            (0, d)
        }
        0xE0 if st.pages > 0 && st.jam_sheet == Some(st.sheets_fed + 1) => {
            st.jam_sheet = None;
            st.pending_sense = Some(JAM_SENSE.to_vec());
            (2, vec![])
        }
        0xE0 if st.pages > 0 => {
            st.pages -= 1;
            st.sheets_fed += 1;
            if st.double_sheet == Some(st.sheets_fed) && st.pages > 0 {
                st.pages -= 1;
            }
            for c in &mut st.counters {
                *c = c.saturating_add(1);
            }
            st.read_state = [(0, false); 2];
            (0, vec![])
        }
        0xE0 => {
            st.pending_sense = Some(FEEDER_EMPTY_SENSE.to_vec());
            if !st.refill.is_empty() {
                st.pages = st.refill[st.refill_next % st.refill.len()];
                st.refill_next += 1;
            }
            (2, vec![])
        }
        // image info: the layout of the variant
        0x28 if cdb.get(2) == Some(&0x80) => {
            let (w, h) = st.image_size;
            (0, vens::image_info_block(v, w, h, st.v1.dpi).to_vec())
        }
        0x28 => {
            let back = cdb.get(5) == Some(&0x80);
            let index = cdb.get(10).copied().unwrap_or(0);
            if v == Variant::Ix100 && back {
                // simplex: there is no back
                st.pending_sense = Some(INVALID_SENSE.to_vec());
                return Some((2, vec![]));
            }
            let side = usize::from(back);
            let want = match v {
                Variant::Ix500 => {
                    (st.sheets_fed.saturating_sub(1).wrapping_mul(2) as u8).wrapping_add(side as u8)
                }
                Variant::Ix100 => 0,
            };
            if index != want {
                st.out_of_order += 1;
            }
            if !back && st.read_state[0].0 == 0 && st.double_sheet == Some(st.sheets_fed) {
                st.double_sheet = None;
                let detect = st
                    .mode_block
                    .as_ref()
                    .is_none_or(|b| b.get(4).is_some_and(|&x| x != 0) || v == Variant::Ix100);
                if detect {
                    st.double_feed = true;
                    st.pending_sense = Some(DOUBLE_FEED_SENSE.to_vec());
                    return Some((2, vec![]));
                }
            }
            let chunk = st.read_state[side].0;
            let tag = (st.tag_pages && chunk == 0).then(|| page_tag(st.sheets_fed, side as u8));
            let chunks = if v == Variant::Ix100 {
                1
            } else {
                st.jpeg_chunks
            };
            let mut d = vec![if v == Variant::Ix500 { index } else { 0 }, chunk];
            let last = if st.images.is_empty() {
                let last = chunk + 1 >= chunks;
                d.extend_from_slice(&stub(chunk, last, tag));
                last
            } else {
                let i = (st.sheets_fed.saturating_sub(1) as usize * 2 + side) % st.images.len();
                let mut img = st.images[i].clone();
                if let Some(tag) = tag {
                    img.splice(2..2, tag);
                }
                if v == Variant::Ix100 {
                    // "a short header, then the JPEG" (scansnack protocol-ix100.md)
                    d.extend_from_slice(&[0, 0, 0, 0]);
                }
                d.extend_from_slice(&img);
                true
            };
            st.read_state[side] = (chunk + 1, last);
            if !last {
                return Some((0, d));
            }
            st.pending_sense = Some(EOM_SENSE.to_vec());
            (2, d)
        }
        0x12 if cdb.get(1) == Some(&0) => {
            let mut d = vec![0u8; in_len.max(36)];
            d[8..16].copy_from_slice(b"FAKE    ");
            d[16..32].copy_from_slice(if v == Variant::Ix100 {
                b"ScanSnap iX100  "
            } else {
                b"ScanSnap iX500  "
            });
            d[32..36].copy_from_slice(if v == Variant::Ix100 {
                b"0V00"
            } else {
                b"0U00"
            });
            (0, d)
        }
        0x03 => (0, st.pending_sense.take().unwrap_or_else(|| vec![0; 18])),
        0xD9 if v == Variant::Ix500 => {
            let mut d: Vec<u8> = st.counters.iter().flat_map(|c| c.to_be_bytes()).collect();
            d.resize(in_len.max(12), 0);
            (0, d)
        }
        // not known on these models (scansnack: `dd` and `dc` answer 5/20/00 on the iX500)
        0xD9 | 0xF1 | 0xDC | 0xDD => {
            st.pending_sense = Some(INVALID_SENSE.to_vec());
            (2, vec![])
        }
        0xD5 => (0, vec![0; 8]),
        0xD6 => {
            st.double_feed = false;
            (0, vec![])
        }
        _ => (0, vec![]),
    })
}

/// Sends `event` three times (50 ms apart) to the registered host's notification port, after
/// `after`. A thread of its own with a blocking socket: the window's test commands call this
/// outside of any async runtime.
pub(super) fn notify(st: Shared, event: u32, after: Duration) {
    std::thread::spawn(move || {
        std::thread::sleep(after);
        let (host, counter) = {
            let mut g = lock(&st);
            g.v1.counter = g.v1.counter.wrapping_add(1);
            let host =
                g.v1.current
                    .as_ref()
                    .map(|(_, r)| SocketAddrV4::new(r.host.0, r.host.1));
            if event == EVENT_POWER_OFF {
                g.v1.current = None;
                g.host = None;
            }
            (host, g.v1.counter)
        };
        let (Some(host), Ok(sock)) = (host, std::net::UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)))
        else {
            return;
        };
        let n = vens::notice(
            event,
            counter,
            Ipv4Addr::LOCALHOST,
            [0x02, 0, 0, 0, 0, 0x05],
        );
        for i in 0..3 {
            if i > 0 {
                std::thread::sleep(Duration::from_millis(50));
            }
            let _ = sock.send_to(&n, host);
        }
    });
}

impl FakeHandle {
    /// iX500/iX100: the scanner's Wi-Fi password (`None`: it has none). Default: the factory
    /// one, `0005` (iX500) or `0010` (iX100).
    pub fn ix500_password(&self, password: Option<&str>) {
        lock(&self.state).v1.password = password.map(str::to_owned);
    }
    /// iX500/iX100: the host table ScanSnap Home's USB set-up wrote; `None` takes any host ID
    /// (the iX100's default). Default for the iX500: [`SETUP_HOST_ID`].
    pub fn ix500_hosts(&self, hosts: Option<Vec<[u8; 8]>>) {
        lock(&self.state).v1.hosts = hosts;
    }
    /// iX500/iX100: whether the search reply names [`SETUP_HOST_ID`] while nobody is registered
    /// (default: yes).
    pub fn ix500_announce_setup(&self, on: bool) {
        lock(&self.state).v1.announce_setup = on;
    }
    /// iX500/iX100: whether the Connect Application's registration is taken (default: yes).
    pub fn ix500_connect_ok(&self, on: bool) {
        lock(&self.state).v1.connect_ok = on;
    }

    /// The status the fake iX500 gives a registration with a host ID it does not know.
    pub fn ix500_unknown_status(&self, status: i32) {
        lock(&self.state).v1.unknown = status;
    }
    /// iX500/iX100: another computer holds the scanner (`-4`).
    pub fn ix500_busy(&self, on: bool) {
        lock(&self.state).v1.busy = on;
    }
    /// iX500/iX100: the registration in force, if any.
    pub fn ix500_registered(&self) -> Option<Registered> {
        lock(&self.state)
            .v1
            .current
            .as_ref()
            .map(|(_, r)| r.clone())
    }
    /// iX500/iX100: every registration so far with the status it got.
    pub fn ix500_attempts(&self) -> Vec<(Registered, i32)> {
        lock(&self.state).v1.attempts.clone()
    }
    /// iX500/iX100: releases (`0x12`) received.
    pub fn ix500_releases(&self) -> u32 {
        lock(&self.state).v1.releases
    }
    /// iX500/iX100: scan frames from another MAC than the registered one.
    pub fn ix500_foreign_frames(&self) -> u32 {
        lock(&self.state).v1.foreign
    }
    /// iX500/iX100: the lid is closed `after` from now: the power-off notice goes to the
    /// registered host and the registration is gone.
    pub fn ix500_power_off(&self, after: Duration) {
        notify(self.state.clone(), EVENT_POWER_OFF, after);
    }
    /// iX500/iX100: whether the status shows the Scan button as pressed.
    pub fn ix500_switch(&self, on: bool) {
        lock(&self.state).v1.switch = on;
    }

    /// iX500/iX100: the Scan button is pressed `after` from now (a UDP notice to the registered
    /// host).
    pub(super) fn ix500_button(&self, after: Duration) {
        notify(self.state.clone(), EVENT_BUTTON, after);
    }
}
