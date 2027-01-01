//! The test scanner as an iX1300 (see [`super::FakeModel::Ix1300`]): the newer `VENS` layout as
//! ix1300-wifi's `PROTOCOL.md` (MIT, commit `22b4592`) describes it. Search and keep-alive on the
//! discovery port, the reservation and release on the control port ("Port2"), the SCSI commands
//! on the scan port ("Port1"), the Scan button as trigger datagrams to the reserved host. All
//! values are made up.
//!
//! What it checks: commands other than `INQUIRY` and `C2` need the reservation (`REQUEST SENSE`
//! without one closes the connection, PROTOCOL.md 7.3); a reservation with another host ID than
//! the registered one gets -6, one while another host holds it -4; READs must name the page and
//! sequence of PROTOCOL.md 8.3 (else 5/24/00). What it plays: the first READ of every side
//! answers 3/80/13 once (PROTOCOL.md 8.3: "often"), every JPEG comes padded (its frame header
//! claims a taller page, as the real one is padded to the window length) and the pixel size names
//! the real height, the front slot when set, a power-off notice.

use std::net::{Ipv4Addr, SocketAddrV4};
use std::time::Duration;

use lectoscan_proto::ix1300::{
    self as proto, CHECK_CONDITION, GOOD, PaperPath, code, page_id, pixel_size_reply, reply_frame,
    status_reply,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpStream, UdpSocket};

use super::{
    DOUBLE_FEED_SENSE, EOM_SENSE, FEEDER_EMPTY_SENSE, FakeHandle, JAM_SENSE, ScanConnGuard, Shared,
    State, lock, page_tag,
};
use crate::Endpoint;

/// Serial number and MAC of the fake iX1300 (made up).
pub const SERIAL: &str = "TEST00000013";
/// MAC of the fake iX1300 (made up, locally administered).
pub const MAC: [u8; 6] = [0x02, 0, 0, 0, 0, 0x13];
/// The host ID the fake has registered by default (PROTOCOL.md's example value).
pub const HOST_ID: [u8; 8] = [0x01, 0x23, 0x45, 0x67, 0x89, 0xAB, 0xCD, 0xEF];
/// Lines the fake pads every JPEG with (the real one pads to the window length).
const PADDING: u16 = 300;

/// 3/80/13, temporary no data (PROTOCOL.md 8.7).
const NO_DATA_YET_SENSE: [u8; 18] = [
    0x70, 0, 0x03, 0, 0, 0, 0, 0x0a, 0, 0, 0, 0, 0x80, 0x13, 0, 0, 0, 0,
];
/// 5/24/00, invalid field (PROTOCOL.md 8.7).
const INVALID_FIELD_SENSE: [u8; 18] = [
    0x70, 0, 0x05, 0, 0, 0, 0, 0x0a, 0, 0, 0, 0, 0x24, 0, 0, 0, 0, 0,
];

/// The iX1300's own state.
#[derive(Debug)]
pub(super) struct V13 {
    /// The registered host ID; `None` as on a scanner never set up with ScanSnap Home.
    host_id: Option<[u8; 8]>,
    /// The holder of the reservation: MAC and where the trigger datagrams go.
    holder: Option<([u8; 6], SocketAddrV4)>,
    /// Another computer holds the scanner (reservations get -4).
    occupied: bool,
    /// Every reservation received.
    reserves: Vec<Vec<u8>>,
    /// Releases received.
    releases: u32,
    /// Keep-alives received from the holder, and whether they are answered.
    keepalives: u32,
    answer_keepalive: bool,
    /// The paper waits in the front slot (one sheet) instead of the top chute.
    front_slot: bool,
    /// Trigger events sent so far (their sequence number).
    seq: u8,
    /// The job: started with `D5`, the 0-based index of the sheet being read, and per side the
    /// next READ sequence and whether 3/80/13 was answered already.
    job: bool,
    sheet: Option<u32>,
    sides: [(u8, bool, bool); 2],
    /// Pixel size READs, page by page.
    pixel_reads: Vec<u8>,
}

impl V13 {
    pub(super) fn new() -> V13 {
        V13 {
            host_id: Some(HOST_ID),
            holder: None,
            occupied: false,
            reserves: Vec::new(),
            releases: 0,
            keepalives: 0,
            answer_keepalive: true,
            front_slot: false,
            seq: 0,
            job: false,
            sheet: None,
            sides: [(0, false, false); 2],
            pixel_reads: Vec::new(),
        }
    }
}

/// The search reply of the fake at `ep`.
pub(super) fn search_reply(ep: &Endpoint) -> Vec<u8> {
    proto::discovery_reply(ep.ip, ep.scan_port, ep.control_port, MAC, SERIAL)
}

/// Answers a keep-alive (`VENS`, seq 1) from the holder: `Some(reply)`, `None` for every other
/// datagram (PROTOCOL.md 5.1: only the holder gets an answer).
pub(super) fn keepalive(st: &mut State, b: &[u8], from: std::net::SocketAddr) -> Option<Vec<u8>> {
    if b.len() < proto::PROBE_LEN || b[0..4] != proto::MAGIC || b[4..8] != [0, 0, 0, 1] {
        return None;
    }
    let v = &mut st.v13;
    let holder = v
        .holder
        .is_some_and(|(_, t)| std::net::IpAddr::V4(*t.ip()) == from.ip());
    if !holder {
        return Some(Vec::new()); // a keep-alive, but not answered
    }
    v.keepalives += 1;
    Some(if v.answer_keepalive {
        proto::keepalive_reply().to_vec()
    } else {
        Vec::new()
    })
}

/// Port2: one reservation or release per connection.
pub(super) async fn control_conn(mut s: TcpStream, st: Shared) {
    if s.write_all(&proto::greeting()).await.is_err() {
        return;
    }
    let mut head = [0u8; 12];
    if s.read_exact(&mut head).await.is_err() || head[4..8] != proto::MAGIC {
        return;
    }
    let len = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize;
    if !(12..=4096).contains(&len) {
        return;
    }
    let mut f = head.to_vec();
    f.resize(len, 0);
    if s.read_exact(&mut f[12..]).await.is_err() {
        return;
    }
    let cmd = u32::from_be_bytes([f[8], f[9], f[10], f[11]]);
    let reply = {
        let mut g = lock(&st);
        g.frames.push((false, f.clone()));
        g.control_cmds.push((cmd, None));
        let v = &mut g.v13;
        match cmd {
            0x11 if len == proto::RESERVE_LEN => {
                v.reserves.push(f.clone());
                let mac: [u8; 6] = f[16..22].try_into().unwrap_or_default();
                let id: [u8; 8] = f[108..116].try_into().unwrap_or_default();
                let result = if f[32..34] != proto::INTERFACE_VERSION.to_be_bytes() {
                    -5
                } else if v.occupied || v.holder.is_some_and(|(m, _)| m != mac) {
                    -4
                } else if v.host_id != Some(id) {
                    -6
                } else {
                    let ip = Ipv4Addr::new(f[44], f[45], f[46], f[47]);
                    let port = u32::from_be_bytes([f[48], f[49], f[50], f[51]]);
                    let port = u16::try_from(port).unwrap_or_default();
                    v.holder = Some((mac, SocketAddrV4::new(ip, port)));
                    0
                };
                proto::result_reply(proto::RESERVE_REPLY_LEN, result)
            }
            0x12 if len == proto::RELEASE_LEN => {
                v.releases += 1;
                v.holder = None;
                v.job = false;
                proto::result_reply(proto::RELEASE_REPLY_LEN, 0)
            }
            _ => return,
        }
    };
    let _ = s.write_all(&reply).await;
}

/// Port1: SCSI commands in 64-byte frames until the connection closes.
pub(super) async fn scan_conn(mut s: TcpStream, st: Shared) {
    let _guard = ScanConnGuard::new(&st);
    if s.write_all(&proto::greeting()).await.is_err() {
        return;
    }
    loop {
        let mut head = [0u8; proto::REQUEST_HEADER];
        if s.read_exact(&mut head).await.is_err() || head[4..8] != proto::MAGIC {
            return;
        }
        let word = |o: usize| u32::from_be_bytes([head[o], head[o + 1], head[o + 2], head[o + 3]]);
        let total = word(0) as usize;
        if !(proto::REQUEST_HEADER..=1 << 20).contains(&total) {
            return;
        }
        let mut out = vec![0u8; total - proto::REQUEST_HEADER];
        if s.read_exact(&mut out).await.is_err() {
            return;
        }
        let cdb_len = (word(32) as usize).min(16);
        let in_len = word(36) as usize;
        let cdb = head[48..48 + cdb_len].to_vec();
        let (answer, delay) = {
            let mut g = lock(&st);
            if g.stall.is_some() && g.stall == cdb.first().copied() {
                g.cdbs.push(cdb);
                continue; // stays silent, the connection stays open
            }
            let mut f = head.to_vec();
            f.extend_from_slice(&out);
            g.frames.push((true, f));
            if cdb.first() == Some(&0xD4) {
                g.mode_block = Some(out.clone());
            }
            let delay = g.feed_delay.filter(|_| cdb.first() == Some(&0xE0));
            (scsi(&mut g, &cdb, in_len), delay)
        };
        let Some((status, data)) = answer else {
            return; // the connection closes
        };
        if let Some(d) = delay {
            tokio::time::sleep(d).await;
        }
        if s.write_all(&reply_frame(status, &data)).await.is_err() {
            return;
        }
    }
}

/// The fake's answer: status and data, `None` to close the connection.
fn scsi(st: &mut State, cdb: &[u8], in_len: usize) -> Option<(u32, Vec<u8>)> {
    let op = *cdb.first()?;
    st.cdbs.push(cdb.to_vec());
    let reserved = st.v13.holder.is_some();
    match op {
        // INQUIRY and C2 work without a reservation (PROTOCOL.md 7.3)
        0x12 => {
            let mut d = vec![0u8; in_len.clamp(36, 0x60)];
            d[8..16].copy_from_slice(b"FUJITSU ");
            d[16..32].copy_from_slice(b"ScanSnap iX1300 ");
            d[32..36].copy_from_slice(b"0J00");
            return Some((GOOD, d));
        }
        0xC2 => {
            let path = match (st.pages, st.v13.front_slot) {
                (0, _) => PaperPath::Empty,
                (_, true) => PaperPath::FrontSlot,
                _ => PaperPath::TopChute,
            };
            return Some((GOOD, status_reply(path, st.v13.host_id)));
        }
        // REQUEST SENSE without a reservation closes the connection
        0x03 if !reserved => return None,
        0x03 => return Some((GOOD, st.pending_sense.take().unwrap_or_else(|| vec![0; 18]))),
        _ if !reserved => {
            st.pending_sense = Some(INVALID_FIELD_SENSE.to_vec());
            return Some((CHECK_CONDITION, vec![]));
        }
        _ => {}
    }
    if let Some((prefix, sense)) = &st.fail
        && cdb.starts_with(prefix)
    {
        st.pending_sense = Some(sense.to_vec());
        return Some((CHECK_CONDITION, vec![]));
    }
    Some(match op {
        0xD5 => {
            st.v13.job = true;
            st.v13.sheet = None;
            (GOOD, vec![0; 8])
        }
        0xD6 => {
            st.v13.job = false;
            st.double_feed = false;
            (GOOD, vec![])
        }
        0xE0 => next_sheet(st),
        0x28 if cdb.get(2) == Some(&0x80) => {
            st.v13.pixel_reads.push(cdb.get(10).copied().unwrap_or(0));
            let (w, h) = st.image_size;
            let dpi = st
                .mode_block
                .as_ref()
                .and_then(|b| b.get(34..36))
                .map_or(300, |d| u16::from_be_bytes([d[0], d[1]]));
            (GOOD, pixel_size_reply(w, h + u32::from(PADDING), h, dpi))
        }
        0x28 => read(st, cdb),
        _ => (GOOD, vec![]),
    })
}

fn next_sheet(st: &mut State) -> (u32, Vec<u8>) {
    if !st.v13.job || st.pages == 0 {
        st.pending_sense = Some(FEEDER_EMPTY_SENSE.to_vec());
        if !st.refill.is_empty() && st.v13.job {
            st.pages = st.refill[st.refill_next % st.refill.len()];
            st.refill_next += 1;
        }
        return (CHECK_CONDITION, vec![]);
    }
    if st.jam_sheet == Some(st.sheets_fed + 1) {
        st.jam_sheet = None;
        st.pending_sense = Some(JAM_SENSE.to_vec());
        return (CHECK_CONDITION, vec![]);
    }
    st.pages -= 1;
    st.sheets_fed += 1;
    if st.double_sheet == Some(st.sheets_fed) && st.pages > 0 {
        st.pages -= 1; // the sheet behind it comes along
    }
    for c in &mut st.counters {
        *c = c.saturating_add(1);
    }
    let v = &mut st.v13;
    v.sheet = Some(v.sheet.map_or(0, |s| s + 1));
    v.sides = [(0, false, false); 2];
    if v.front_slot {
        // the front slot takes one sheet (PROTOCOL.md 8.9)
        st.pages = 0;
    }
    (GOOD, vec![])
}

/// An image READ (PROTOCOL.md 8.3).
fn read(st: &mut State, cdb: &[u8]) -> (u32, Vec<u8>) {
    let back = cdb.get(5) == Some(&0x80);
    let (page, seq) = (cdb.get(10).copied(), cdb.get(11).copied());
    let Some(index) = st.v13.sheet else {
        st.pending_sense = Some(FEEDER_EMPTY_SENSE.to_vec());
        return (CHECK_CONDITION, vec![]);
    };
    let side = usize::from(back);
    let (next, done, waited) = st.v13.sides[side];
    if page != Some(page_id(index, back)) || seq != Some(next) || done {
        st.out_of_order += 1;
        st.pending_sense = Some(INVALID_FIELD_SENSE.to_vec());
        return (CHECK_CONDITION, vec![]);
    }
    if !waited {
        st.v13.sides[side].2 = true;
        st.pending_sense = Some(NO_DATA_YET_SENSE.to_vec());
        return (CHECK_CONDITION, vec![]);
    }
    if !back && next == 0 && st.double_sheet == Some(st.sheets_fed) {
        st.double_sheet = None;
        let detect = st
            .mode_block
            .as_ref()
            .is_none_or(|b| b.get(4).is_some_and(|&v| v != 0));
        if detect {
            st.double_feed = true;
            st.pending_sense = Some(DOUBLE_FEED_SENSE.to_vec());
            return (CHECK_CONDITION, vec![]);
        }
    }
    let chunks = if back {
        st.jpeg_chunks_back.unwrap_or(st.jpeg_chunks)
    } else {
        st.jpeg_chunks
    };
    let jpeg = side_jpeg(st, back);
    // the JPEG cut into `chunks` parts, the last one ends the side
    let size = jpeg.len().div_ceil(usize::from(chunks.max(1)));
    let start = usize::from(next) * size;
    let end = (start + size).min(jpeg.len());
    let last = usize::from(next) + 1 >= usize::from(chunks) || end >= jpeg.len();
    let mut d = vec![page_id(index, back), next];
    d.extend_from_slice(&jpeg[start.min(end)..end]);
    st.v13.sides[side] = (next.saturating_add(1), last, true);
    if last {
        st.pending_sense = Some(EOM_SENSE.to_vec());
        (CHECK_CONDITION, d)
    } else {
        (GOOD, d)
    }
}

/// The JPEG of a side: an image given to the fake (cycled) or a small stub, its frame header
/// claiming [`PADDING`] more lines than the real height.
fn side_jpeg(st: &State, back: bool) -> Vec<u8> {
    let (w, h) = st.image_size;
    let mut j = if st.images.is_empty() {
        let mut j = vec![0xff, 0xd8, 0xff, 0xc0, 0x00, 0x11, 0x08];
        j.extend_from_slice(&(h as u16).to_be_bytes());
        j.extend_from_slice(&(w as u16).to_be_bytes());
        j.extend_from_slice(&[3, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1]);
        j.extend_from_slice(&[0x11; 32]);
        j.extend_from_slice(&[0xff, 0xd9]);
        j
    } else {
        let i =
            (st.sheets_fed.saturating_sub(1) as usize * 2 + usize::from(back)) % st.images.len();
        st.images[i].clone()
    };
    pad(&mut j);
    if st.tag_pages {
        j.splice(2..2, page_tag(st.sheets_fed, u8::from(back)));
    }
    j
}

/// Makes the frame header claim [`PADDING`] more lines.
fn pad(j: &mut [u8]) {
    let mut i = 2;
    while i + 9 <= j.len() && j[i] == 0xff {
        let marker = j[i + 1];
        let len = usize::from(u16::from_be_bytes([j[i + 2], j[i + 3]]));
        if (0xc0..=0xc3).contains(&marker) {
            let h = u16::from_be_bytes([j[i + 5], j[i + 6]]).saturating_add(PADDING);
            j[i + 5..i + 7].copy_from_slice(&h.to_be_bytes());
            return;
        }
        i += 2 + len;
    }
}

/// Sends one trigger event three times (50 ms apart instead of the real 0.5 s; PROTOCOL.md 6) to
/// the holder of the reservation, after `d`. Without a holder nothing is sent.
pub(super) async fn notify(st: Shared, d: Duration, code: u32, long_press: bool) {
    tokio::time::sleep(d).await;
    let (to, seq) = {
        let mut g = lock(&st);
        let v = &mut g.v13;
        v.seq = if v.seq == 255 { 1 } else { v.seq + 1 };
        (v.holder.map(|(_, t)| t), v.seq)
    };
    let (Some(to), Ok(sock)) = (to, UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await) else {
        return;
    };
    let pkt = proto::trigger(code, seq, long_press);
    for i in 0..3 {
        if i > 0 {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let _ = sock.send_to(&pkt, to).await;
    }
}

impl FakeHandle {
    /// iX1300: the registered host ID; `None` as on a scanner never set up with ScanSnap Home
    /// (default: [`HOST_ID`]).
    pub fn ix1300_host_id(&self, id: Option<[u8; 8]>) {
        lock(&self.state).v13.host_id = id;
    }
    /// iX1300: another computer holds the scanner (reservations get -4), or lets it go.
    pub fn ix1300_occupied(&self, on: bool) {
        lock(&self.state).v13.occupied = on;
    }
    /// iX1300: whether this host holds the reservation now.
    pub fn ix1300_reserved(&self) -> bool {
        lock(&self.state).v13.holder.is_some()
    }
    /// iX1300: where the trigger datagrams go (the holder's address and trigger port).
    pub fn ix1300_trigger_target(&self) -> Option<SocketAddrV4> {
        lock(&self.state).v13.holder.map(|(_, t)| t)
    }
    /// iX1300: every reservation received, as sent.
    pub fn ix1300_reservations(&self) -> Vec<Vec<u8>> {
        lock(&self.state).v13.reserves.clone()
    }
    /// iX1300: releases received.
    pub fn ix1300_releases(&self) -> u32 {
        lock(&self.state).v13.releases
    }
    /// iX1300: keep-alives received from the holder.
    pub fn ix1300_keepalives(&self) -> u32 {
        lock(&self.state).v13.keepalives
    }
    /// iX1300: answer the keep-alive (default) or stay silent, as a scanner that dropped the
    /// reservation.
    pub fn ix1300_answer_keepalive(&self, on: bool) {
        lock(&self.state).v13.answer_keepalive = on;
    }
    /// iX1300: the paper waits in the front slot (one sheet) instead of the top chute.
    pub fn ix1300_front_slot(&self, on: bool) {
        lock(&self.state).v13.front_slot = on;
    }
    /// iX1300: the page IDs of the pixel size READs so far.
    pub fn ix1300_pixel_reads(&self) -> Vec<u8> {
        lock(&self.state).v13.pixel_reads.clone()
    }
    /// iX1300: a long press of the Scan button `d` from now.
    pub fn ix1300_long_press_after(&self, d: Duration) {
        tokio::spawn(notify(self.state.clone(), d, code::SCAN, true));
    }
    /// iX1300: the scanner turns itself off `d` from now (the notice; it stays reachable).
    pub fn ix1300_power_off_after(&self, d: Duration) {
        tokio::spawn(notify(self.state.clone(), d, code::POWER_OFF, false));
    }
}
