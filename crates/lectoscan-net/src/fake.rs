//! In-process fake scanner on 127.0.0.1 (ephemeral ports) that speaks the ssNR protocol and can
//! answer discovery like scanners of the other dialects (see [`FakeReply`]). It plays an iX1600
//! (the default), an iX1500, an iX2500 with its HTTPS API, an iX1300 in the newer `VENS` layout
//! or an iX500 or iX100 in the older one (see [`FakeModel`], [`ix2500`], [`ix1300`] and
//! [`ix500`]).
//!
//! Options are set on the [`FakeHandle`] and take effect immediately.

use std::collections::HashMap;
use std::future::Future;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use lectoscan_proto::frame::{FrameReader, MAGIC};
use lectoscan_proto::status::button_notice;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::task::{JoinHandle, JoinSet};
use tokio::time::Instant;

use crate::Endpoint;

pub mod ix1300;
pub mod ix2500;
pub use ix2500::FakeApproval;
pub mod ix500;

const FEEDER_EMPTY_SENSE: [u8; 18] = [
    0xf0, 0, 0x03, 0, 0, 0, 0, 0x0a, 0, 0, 0, 0, 0x80, 0x03, 0, 0, 0, 0,
];
const JAM_SENSE: [u8; 18] = [
    0xf0, 0, 0x03, 0, 0, 0, 0, 0x0a, 0, 0, 0, 0, 0x80, 0x01, 0, 0, 0, 0,
];
/// Double feed: key 3, ASC 0x80, ASCQ 0x07 (see `Sense::is_double_feed`).
const DOUBLE_FEED_SENSE: [u8; 18] = [
    0xf0, 0, 0x03, 0, 0, 0, 0, 0x0a, 0, 0, 0, 0, 0x80, 0x07, 0, 0, 0, 0,
];
/// The status error code the iX1600 showed with the double feed bit after an overlapping sheet.
const OVERLAP_CODE: u8 = 0x55;
const EOM_SENSE: [u8; 18] = [
    0xf0, 0, 0x60, 0, 0, 0, 0, 0x0a, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
];
/// 3/80/33, "Wi-Fi control error": the iX1500's answer to `D5` without a `0x0610` before it
/// (scansnack `docs/protocol-ix1500.md`, "Sense codes", live).
const NOT_SELECTED_SENSE: [u8; 18] = [
    0xf0, 0, 0x03, 0, 0, 0, 0, 0x0a, 0, 0, 0, 0, 0x80, 0x33, 0, 0, 0, 0,
];
/// 5/20/00, invalid command: how the fake iX1500 answers `F1` (made up: what a real iX1500 does
/// with it is not known; ScanSnap Home never sends it there).
const INVALID_SENSE: [u8; 18] = [
    0xf0, 0, 0x05, 0, 0, 0, 0, 0x0a, 0, 0, 0, 0, 0x20, 0, 0, 0, 0, 0,
];

/// The model the fake plays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FakeModel {
    /// The iX1600, as in our captures (the default).
    Ix1600,
    /// The iX1500, from the bytes documented by scansnack (`docs/protocol-ix1500.md`): discovery
    /// as `ScanSnap iX1500`, device name `iX1500-TEST000015` in the `0x13` reply, JSON calls
    /// checked for the exact length, `F1` refused, `D5` refused with 3/80/33 unless a `0x0610`
    /// came first, and the Scan button sent as UDP notices to the registered host port (three
    /// per press, 50 ms apart instead of the real 0.5 s; the `C2` status stays quiet, so only the
    /// notice tells of the press).
    Ix1500,
    /// The iX2500, from the requests and replies snapctl documents (see [`ix2500`]): the `ssNR`
    /// search answered with the 164-byte reply, control and scan ports closed, the JSON API on
    /// HTTPS with a test certificate, approval on the "touch panel" (see [`FakeApproval`]), the
    /// Scan button as byte 4 bit 0 of the hardware status for 1.5 s.
    Ix2500,
    /// The iX500 in the older `VENS` dialect (see [`ix500`]): the 132-byte search reply, the
    /// registration with the Wi-Fi password `0005` and ScanSnap Home's host ID, duplex sheets
    /// with the image indices, the Scan button as a UDP notice.
    Ix500,
    /// The iX100 like the [`Ix500`](FakeModel::Ix500), with password `0010`, any host ID, the
    /// front side only and one sheet per feed.
    Ix100,
    /// The iX1300, from ix1300-wifi's `PROTOCOL.md` (see [`ix1300`]): the `VENS` search answered
    /// with the 144-byte reply (no password), the reservation with the registered host ID on the
    /// control port, SCSI commands in `VENS` frames on the scan port, the Scan button as trigger
    /// datagrams to the reserved host (three per press, 50 ms apart).
    Ix1300,
}

struct State {
    pages: u32,
    /// The job fed a sheet and no error stopped it: the feeder runs.
    feeding: bool,
    reject: bool,
    not_selected: bool,
    drip: bool,
    button_at: Option<Instant>,
    pulse_done: bool,
    pulse_only: bool,
    stall: Option<u8>,
    fail: Option<(Vec<u8>, [u8; 18])>,
    stall_control: Option<u32>,
    jpeg_chunks: u8,
    jpeg_chunks_back: Option<u8>,
    sof_height: Option<u16>,
    /// Image info answered with status 0 but only a few bytes.
    short_info: bool,
    /// Real JPEGs to deliver instead of the stub data, cycled per side; with their size.
    images: Vec<Vec<u8>>,
    image_size: (u32, u32),
    jam_sheet: Option<u32>,
    /// This sheet (counted like `sheets_fed`) is pulled in together with the next one: reading
    /// its front fails with a double feed when the D4 block asks for detection (see
    /// [`FakeHandle::double_feed_after`]).
    double_sheet: Option<u32>,
    /// Set while a detected double feed is not released yet: the C2 status shows it.
    double_feed: bool,
    /// This sheet (counted like `sheets_fed`) overlaps (see [`FakeHandle::overlap_after`]).
    overlap_sheet: Option<u32>,
    /// The status error code shown with the double feed bit after an overlap, until the next
    /// sheet is fed.
    overlap_code: Option<u8>,
    /// The last D4 block received.
    mode_block: Option<Vec<u8>>,
    sheets_fed: u32,
    /// Every side carries a comment naming its sheet and side (see [`FakeHandle::tag_pages`]).
    tag_pages: bool,
    /// The scan connection closes when this sheet's back side is read.
    drop_sheet: Option<u32>,
    /// Set by [`scsi`]: close the scan connection now instead of answering.
    hang_up: bool,
    /// Every feed is answered only after this long.
    feed_delay: Option<Duration>,
    /// Sheet counts the feeder is refilled with, in turn, each time it runs empty (see
    /// [`FakeHandle::refill`]), and the index of the next one.
    refill: Vec<u32>,
    refill_next: usize,
    /// Per side: next chunk expected and whether the side is finished, for the current sheet.
    read_state: [(u8, bool); 2],
    last_side: Option<u8>,
    out_of_order: usize,
    pending_sense: Option<Vec<u8>>,
    cdbs: Vec<Vec<u8>>,
    control_cmds: Vec<(u32, Option<u16>)>,
    open_scan: usize,
    max_scan: usize,
    pairing: bool,
    reject_list: bool,
    /// Answers 0x0200 with an error (see [`FakeHandle::reject_selected_profile`]).
    reject_selected: bool,
    /// Password a network folder's account needs (see [`FakeHandle::folder_password`]).
    folder_password: Option<String>,
    list_delay: Option<Duration>,
    /// 0x0110 is accepted but the profiles are not stored (see [`FakeHandle::forget_profiles`]).
    forget_profiles: bool,
    fail_read_after_write: bool,
    list_written: bool,
    /// `conn_user` + `version` of the user list; profiles are kept per selected host.
    list: Value,
    profiles: HashMap<String, Value>,
    /// Profile chosen on the panel (see [`FakeHandle::select_profile`]).
    panel_profile: Option<String>,
    /// How discovery probes are answered (see [`FakeHandle::answer_as`]).
    replies: Vec<FakeReply>,
    /// Tags of the discovery probes received, in order.
    probes: Vec<[u8; 4]>,
    /// The page counters the `D9` read answers (total, second, third); every sheet fed adds one
    /// to each (made up: how the real counters count is not known).
    counters: [u32; 3],
    /// Bytes the `D9` read answers instead of the counters (see [`FakeHandle::counter_reply`]).
    counter_reply: Option<Vec<u8>>,
    /// Every TCP frame received, in order: `true` for the scan channel (see
    /// [`FakeHandle::frames`]).
    frames: Vec<(bool, Vec<u8>)>,
    /// The model played.
    model: FakeModel,
    /// Host address and port of the last registration (`0x11`).
    host: Option<SocketAddrV4>,
    /// A `0x0610` came since the last `D6` (iX1500: `D5` needs it).
    profile_selected: bool,
    /// Button presses notified by UDP so far (the notice's counter).
    presses: u8,
    /// No search or keep-alive is answered.
    mute: bool,
    /// The iX2500's sessions, keys, profiles and job.
    v2: ix2500::V2,
    /// The iX500's and iX100's password, host table and registration.
    v1: ix500::V1,
    /// The iX1300's reservation, host ID, keep-alives and job.
    v13: ix1300::V13,
}

/// One way the fake answers discovery (see [`FakeHandle::answer_as`]). All replies are made up;
/// the layouts follow `lectoscan_proto::probe::parse_discovery_reply`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FakeReply {
    /// Answers the `ssNR` probe with the 144-byte reply of an iX1600 (the default).
    Ix1600,
    /// Answers the `ssNR` probe with the 144-byte reply of an iX1500 (scansnack
    /// `docs/protocol-ix1500.md`, "Discovery and heartbeat": model `ScanSnap iX1500 ` padded with
    /// a space, device name and serial made up).
    Ix1500,
    /// Answers the `VENS` probe with the newer 144-byte `VENS` reply of an iX1300 (password set).
    Ix1300,
    /// Answers the `VENS` probe with the older 132-byte `VENS` reply of an iX500 (interface
    /// version 6).
    Ix500,
    /// Answers the `V2ss` probe with a `V2ss` reply in the 144-byte layout, model
    /// `ScanSnap iX2500` (invented: no `V2ss` reply has been seen yet).
    V2ss,
    /// Answers the `ssNR` probe with a 48-byte datagram tagged `XXXX`.
    Unknown,
    /// Answers the `ssNR` probe with the 164-byte reply of an iX2500 (snapctl
    /// `docs/protocol.md` section 2.2; serial and MAC made up), naming the computer selected on
    /// the panel.
    Ix2500,
    /// Answers the `VENS` probe with the 132-byte reply of the fake iX100 (see [`ix500`]).
    Ix100,
    /// Answers the `VENS` probe with the 144-byte reply of an iX1300 without a password (the
    /// layout of ix1300-wifi `PROTOCOL.md` 5.2; serial and MAC made up).
    Ix1300Open,
}

/// Length, product name, device name, serial number and last MAC byte of a fake reply.
type ReplyFields = (usize, &'static [u8], &'static [u8], &'static [u8], u8);

impl FakeReply {
    /// The probe tag this reply answers (also the tag of the reply, except for `Unknown`).
    fn answers(self) -> [u8; 4] {
        match self {
            FakeReply::Ix1600 | FakeReply::Ix1500 | FakeReply::Unknown | FakeReply::Ix2500 => {
                *b"ssNR"
            }
            FakeReply::Ix1300 | FakeReply::Ix1300Open | FakeReply::Ix500 | FakeReply::Ix100 => {
                *b"VENS"
            }
            FakeReply::V2ss => *b"V2ss",
        }
    }

    /// The reply datagram for a fake at `ep`.
    fn bytes(self, ep: &Endpoint) -> Vec<u8> {
        let (len, model, name, serial, last): ReplyFields = match self {
            FakeReply::Ix1600 => (144, b"ScanSnap iX1600", b"", b"", 0),
            FakeReply::Ix1500 => (
                144,
                b"ScanSnap iX1500 ",
                b"iX1500-TEST000015",
                b"TEST00000015",
                0x15,
            ),
            FakeReply::Ix1300 => (
                144,
                b"ScanSnap iX1300",
                b"iX1300-TEST000013",
                b"TEST00000013",
                0x13,
            ),
            FakeReply::Ix500 => (132, b"ScanSnap iX500  ", b"iX500-TEST000005", b"", 0x05),
            FakeReply::V2ss => (
                144,
                b"ScanSnap iX2500",
                b"iX2500-TEST000025",
                b"TEST00000025",
                0x25,
            ),
            FakeReply::Unknown => {
                let mut r = vec![0u8; 48];
                r[..4].copy_from_slice(b"XXXX");
                return r;
            }
            FakeReply::Ix2500 => {
                return lectoscan_proto::ix2500::discovery_reply(ix2500::SERIAL, ix2500::MAC, None);
            }
            FakeReply::Ix100 => (132, b"ScanSnap iX100  ", b"iX100-TEST000010", b"", 0x10),
            FakeReply::Ix1300Open => return ix1300::search_reply(ep),
        };
        let mut r = vec![0u8; len];
        r[..4].copy_from_slice(&self.answers());
        match self {
            FakeReply::Ix1300 => r[12..16].copy_from_slice(&1u32.to_be_bytes()),
            FakeReply::Ix500 | FakeReply::Ix100 => {
                r[8..10].copy_from_slice(&6u16.to_be_bytes());
                r[10..12].copy_from_slice(&0x30u16.to_be_bytes());
                r[12..16].copy_from_slice(&[0xff; 4]);
            }
            _ => {}
        }
        r[16..20].copy_from_slice(&ep.ip.octets());
        r[20..24].copy_from_slice(&u32::from(ep.scan_port).to_be_bytes());
        r[24..28].copy_from_slice(&u32::from(ep.control_port).to_be_bytes());
        if last != 0 {
            r[28..34].copy_from_slice(&[0x02, 0, 0, 0, 0, last]);
        }
        r[40..40 + name.len()].copy_from_slice(name);
        r[104..104 + model.len()].copy_from_slice(model);
        r[132..132 + serial.len()].copy_from_slice(serial);
        r
    }
}

type Shared = Arc<Mutex<State>>;

impl State {
    /// The computer selected on the iX2500's panel.
    fn v2_selected(&self) -> Option<[u8; 16]> {
        self.v2.selected()
    }
}

fn lock(s: &Shared) -> MutexGuard<'_, State> {
    s.lock().unwrap_or_else(|e| e.into_inner())
}

/// Entry point: starts a fake scanner.
pub struct FakeScanner;

/// Controls a running fake scanner; dropping it shuts the fake down.
pub struct FakeHandle {
    state: Shared,
    tasks: Vec<JoinHandle<()>>,
}

impl FakeScanner {
    /// Binds control, scan and discovery on 127.0.0.1 port 0 and starts serving.
    ///
    /// Defaults: one page in the feeder, no button press, registration accepted.
    pub async fn start() -> (Endpoint, FakeHandle) {
        let ip = Ipv4Addr::LOCALHOST;
        let control = TcpListener::bind((ip, 0)).await.expect("bind control");
        let scan = TcpListener::bind((ip, 0)).await.expect("bind scan");
        let udp = UdpSocket::bind((ip, 0)).await.expect("bind discovery");
        let https = TcpListener::bind((ip, 0)).await.expect("bind https");
        let port = |a: std::io::Result<SocketAddr>| a.expect("local addr").port();
        let ep = Endpoint {
            ip,
            control_port: port(control.local_addr()),
            scan_port: port(scan.local_addr()),
            discovery_port: port(udp.local_addr()),
            https_port: port(https.local_addr()),
        };
        let state = Arc::new(Mutex::new(State {
            pages: 1,
            feeding: false,
            reject: false,
            not_selected: false,
            drip: false,
            button_at: None,
            pulse_done: false,
            pulse_only: false,
            stall: None,
            fail: None,
            stall_control: None,
            jpeg_chunks: 1,
            jpeg_chunks_back: None,
            sof_height: None,
            short_info: false,
            images: Vec::new(),
            image_size: (2608, 832),
            jam_sheet: None,
            double_sheet: None,
            double_feed: false,
            overlap_sheet: None,
            overlap_code: None,
            mode_block: None,
            sheets_fed: 0,
            tag_pages: false,
            drop_sheet: None,
            hang_up: false,
            feed_delay: None,
            refill: Vec::new(),
            refill_next: 0,
            read_state: [(0, false); 2],
            last_side: None,
            out_of_order: 0,
            pending_sense: None,
            cdbs: Vec::new(),
            control_cmds: Vec::new(),
            open_scan: 0,
            max_scan: 0,
            pairing: false,
            reject_list: false,
            reject_selected: false,
            folder_password: None,
            list_delay: None,
            forget_profiles: false,
            fail_read_after_write: false,
            list_written: false,
            list: json!({"conn_user":{"select":{"id":"0000000000000000","kind":1},"users":[]},"version":3}),
            profiles: HashMap::new(),
            panel_profile: None,
            replies: vec![FakeReply::Ix1600],
            probes: Vec::new(),
            counters: [1234, 1234, 1234],
            counter_reply: None,
            frames: Vec::new(),
            model: FakeModel::Ix1600,
            host: None,
            profile_selected: false,
            presses: 0,
            mute: false,
            v2: ix2500::V2::new(),
            v1: ix500::V1::new(),
            v13: ix1300::V13::new(),
        }));
        let tasks = vec![
            serve(control, state.clone(), control_conn),
            serve(scan, state.clone(), scan_conn),
            tokio::spawn(discovery(udp, ep, state.clone())),
            ix2500::serve(https, state.clone()),
        ];
        (ep, FakeHandle { state, tasks })
    }

    /// Starts a fake that plays `model` (see [`FakeHandle::model`]).
    pub async fn start_as(model: FakeModel) -> (Endpoint, FakeHandle) {
        let (ep, h) = Self::start().await;
        h.model(model);
        (ep, h)
    }
}

impl Drop for FakeHandle {
    fn drop(&mut self) {
        for t in &self.tasks {
            t.abort();
        }
    }
}

impl FakeHandle {
    /// Plays `model` from now on; discovery answers as that model alone.
    pub fn model(&self, model: FakeModel) {
        let mut g = lock(&self.state);
        g.model = model;
        g.replies = vec![match model {
            FakeModel::Ix1600 => FakeReply::Ix1600,
            FakeModel::Ix1500 => FakeReply::Ix1500,
            FakeModel::Ix2500 => FakeReply::Ix2500,
            FakeModel::Ix500 => FakeReply::Ix500,
            FakeModel::Ix100 => FakeReply::Ix100,
            FakeModel::Ix1300 => FakeReply::Ix1300Open,
        }];
        g.v1.reset_for(model);
    }
    /// Host address and port of the last registration (`0x11`), if any.
    pub fn registered_host(&self) -> Option<SocketAddrV4> {
        lock(&self.state).host
    }
    /// Answers discovery probes as these replies say, each to its own probe (default: only the
    /// iX1600 to `ssNR`); `&[]` answers none.
    pub fn answer_as(&self, replies: &[FakeReply]) {
        lock(&self.state).replies = replies.to_vec();
    }
    /// Tags of the discovery probes received so far, in order.
    pub fn probes_received(&self) -> Vec<[u8; 4]> {
        lock(&self.state).probes.clone()
    }
    /// Sets the page counters the `D9` read answers (default: 1234 each); every sheet fed adds
    /// one to each.
    pub fn counters(&self, total: u32, b: u32, c: u32) {
        lock(&self.state).counters = [total, b, c];
    }
    /// The page counters now.
    pub fn counters_now(&self) -> [u32; 3] {
        lock(&self.state).counters
    }
    /// The `D9` read answers exactly these bytes (status 0) instead of the counters; `None`
    /// answers the counters again.
    pub fn counter_reply(&self, bytes: Option<Vec<u8>>) {
        lock(&self.state).counter_reply = bytes;
    }
    /// Sets the number of sheets in the feeder.
    pub fn pages(&self, n: u32) {
        lock(&self.state).pages = n;
    }
    /// Loads `counts[0]` sheets now and, each time the feeder runs empty (the end of a scan),
    /// the next count, cycling: like a person putting new paper in after every scan. `&[]`
    /// stops it.
    pub fn refill(&self, counts: &[u32]) {
        let mut s = lock(&self.state);
        s.pages = counts.first().copied().unwrap_or(s.pages);
        s.refill = counts.to_vec();
        s.refill_next = 1;
    }
    /// The button is pressed `d` from now (iX1600: shown in the status until the next D5..D6 run
    /// ends; iX1500: notified by UDP to the registered host, see [`FakeModel::Ix1500`]).
    pub fn button_after(&self, d: Duration) {
        let mut s = lock(&self.state);
        if s.model == FakeModel::Ix1500 {
            drop(s);
            tokio::spawn(notify_button(self.state.clone(), d));
            return;
        }
        if matches!(s.model, FakeModel::Ix500 | FakeModel::Ix100) {
            drop(s);
            self.ix500_button(d);
            return;
        }
        if s.model == FakeModel::Ix1300 {
            drop(s);
            tokio::spawn(ix1300::notify(
                self.state.clone(),
                d,
                lectoscan_proto::ix1300::code::SCAN,
                false,
            ));
            return;
        }
        s.button_at = Some(Instant::now() + d);
        s.pulse_done = false;
        s.pulse_only = false;
    }
    /// Answers no search and no keep-alive any more (or again), as a real iX1600 at times does
    /// while it works otherwise.
    pub fn mute(&self, on: bool) {
        lock(&self.state).mute = on;
    }
    /// Tells the registered host by UDP of `code`, as an iX1600 does when somebody presses Scan (1)
    /// or uses its panel.
    pub async fn tell(&self, code: u32) {
        let (host, counter) = {
            let mut g = lock(&self.state);
            g.presses = g.presses.wrapping_add(1);
            (g.host.expect("a registered host"), g.presses)
        };
        let mut notice = button_notice(counter, Ipv4Addr::LOCALHOST, [0x02, 0, 0, 0, 0, 0x16]);
        notice[8..12].copy_from_slice(&code.to_be_bytes());
        let sock = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await;
        let sock = sock.expect("bind a notice");
        for _ in 0..3 {
            let _ = sock.send_to(&notice, host).await;
        }
    }
    /// Like [`button_after`](Self::button_after), but only the one-poll pulse in byte 4 is
    /// set; the request in byte 14 stays 0.
    pub fn button_pulse_only_after(&self, d: Duration) {
        let mut s = lock(&self.state);
        s.button_at = Some(Instant::now() + d);
        s.pulse_done = false;
        s.pulse_only = true;
    }
    /// Never answers CDBs starting with `cdb_byte` (the connection stays open).
    pub fn stall_on(&self, cdb_byte: u8) {
        lock(&self.state).stall = Some(cdb_byte);
    }
    /// A JPEG is delivered in `n` READ chunks (status 0 for all but the last, which gets 2).
    pub fn jpeg_chunks(&self, n: u8) {
        lock(&self.state).jpeg_chunks = n.max(1);
    }
    /// Answers every CDB that starts with `prefix` with CHECK CONDITION and then `sense`.
    pub fn fail_on(&self, prefix: &[u8], sense: [u8; 18]) {
        lock(&self.state).fail = Some((prefix.to_vec(), sense));
    }
    /// Never answers control command `cmd` (the connection stays open).
    pub fn stall_control(&self, cmd: u32) {
        lock(&self.state).stall_control = Some(cmd);
    }
    /// Lifts `stall_on`.
    pub fn clear_stall(&self) {
        lock(&self.state).stall = None;
    }
    /// The back side gets `n` chunks instead of the front's count.
    pub fn jpeg_chunks_back(&self, n: u8) {
        lock(&self.state).jpeg_chunks_back = Some(n.max(1));
    }
    /// Delivers real JPEGs (in one chunk each) instead of stub data: front of sheet 1 gets
    /// `images[0]`, its back `images[1]`, and so on, cycling. Width and height go into the
    /// image info.
    pub fn images(&self, images: Vec<Vec<u8>>, width: u32, height: u32) {
        let mut st = lock(&self.state);
        st.images = images;
        st.image_size = (width, height);
    }
    /// The JPEG gets a frame header (SOF0) claiming this height, like the iX1600 at 600 dpi;
    /// the image info still reports 832.
    pub fn jpeg_sof_height(&self, h: u16) {
        lock(&self.state).sof_height = Some(h);
    }
    /// Feeding sheet `n` (1-based, counted since the fake started) fails with a paper jam
    /// (sense 3/80/01). Once: the sheet stays in the feeder, as after clearing the jam.
    pub fn jam_on_sheet(&self, n: u32) {
        lock(&self.state).jam_sheet = Some(n);
    }
    /// The image info comes back with status 0 but too short to hold the size.
    pub fn short_image_info(&self) {
        lock(&self.state).short_info = true;
    }
    /// The `k`-th sheet fed from now on (1 = the next one) jams, once.
    pub fn jam_after(&self, k: u32) {
        let mut g = lock(&self.state);
        g.jam_sheet = Some(g.sheets_fed + k.max(1));
    }
    /// The `k`-th sheet fed from now on (1 = the next one) is pulled in together with the sheet
    /// after it, once. With double feed detection on in the D4 block (byte 4 not 0) reading its
    /// front fails with sense 3/80/07, the C2 status shows the double feed (byte 6 bit 0) until
    /// the job is released, and both sheets have left the feeder (as when they were taken out of
    /// the scanner). With detection off the two go through as one sheet, unnoticed: the second
    /// one is missing from the scan.
    pub fn double_feed_after(&self, k: u32) {
        let mut g = lock(&self.state);
        g.double_sheet = Some(g.sheets_fed + k.max(1));
    }
    /// The `k`-th sheet fed from now on (1 = the next one) overlaps, once (a sticky note on it,
    /// or two sheets stuck together all over), as the iX1600 reported it to ScanSnap Home: the
    /// sheet is fed and read as usual, and with double feed detection on in the D4 block the C2
    /// status shows the double feed bit (byte 6 bit 0) with error code `0x55` (byte 7) from its
    /// feed on. The release (D6) leaves that as it is; feeding the next sheet clears it.
    pub fn overlap_after(&self, k: u32) {
        let mut g = lock(&self.state);
        g.overlap_sheet = Some(g.sheets_fed + k.max(1));
    }
    /// The last D4 block the fake received, if any.
    pub fn mode_block(&self) -> Option<Vec<u8>> {
        lock(&self.state).mode_block.clone()
    }
    /// Every delivered side carries a JPEG comment `lectoscan-fake sheet <n> <front|back>` right
    /// after its start marker, `n` counting the sheets fed since the fake started: every page is
    /// unique and can be found again in saved files (see [`page_tags`]).
    pub fn tag_pages(&self) {
        lock(&self.state).tag_pages = true;
    }
    /// The `k`-th sheet fed from now on (1 = the next one) loses the connection: the scan
    /// connection closes when its back side is read, as when the network drops in the middle of
    /// a scan. Once.
    pub fn drop_connection_after(&self, k: u32) {
        let mut g = lock(&self.state);
        g.drop_sheet = Some(g.sheets_fed + k.max(1));
    }
    /// Every feed (E0) is answered only after `d`, so a scan takes a while.
    pub fn feed_delay(&self, d: Duration) {
        lock(&self.state).feed_delay = Some(d);
    }
    /// Sheets fed since the fake started.
    pub fn sheets_fed(&self) -> u32 {
        lock(&self.state).sheets_fed
    }
    /// READs that did not follow the alternating order (front, back, front, … per chunk).
    pub fn out_of_order(&self) -> usize {
        lock(&self.state).out_of_order
    }
    /// Answers registration (0x11) with a refusal.
    pub fn reject_registration(&self) {
        lock(&self.state).reject = true;
    }
    /// Lifts [`reject_registration`](Self::reject_registration), as when ScanSnap Home lets go.
    pub fn accept_registration(&self) {
        lock(&self.state).reject = false;
    }
    /// Replaces the profiles of the user selected now (e.g. `[]`: the user has none).
    pub fn set_profiles(&self, profiles: Value) {
        let mut g = lock(&self.state);
        let sel = selected(&g.list);
        g.profiles.insert(sel, profiles);
    }
    /// Answers registration like a scanner whose panel has another host selected (fffffff9).
    pub fn not_selected(&self) {
        lock(&self.state).not_selected = true;
    }
    /// The user picks this host on the panel: registration works again and the list selects it.
    pub fn set_selected(&self, host_id_hex: &str) {
        let mut g = lock(&self.state);
        g.not_selected = false;
        g.list["conn_user"]["select"]["id"] = json!(host_id_hex);
    }
    /// Sets the user list (`conn_user`, `profiles`, `version`); the profiles belong to the selected host.
    pub fn initial_list(&self, list: Value) {
        let mut g = lock(&self.state);
        let sel = selected(&list);
        g.profiles
            .insert(sel, list.get("profiles").cloned().unwrap_or(json!([])));
        g.list = json!({"conn_user": list.get("conn_user").cloned().unwrap_or(Value::Null),
            "version": list.get("version").cloned().unwrap_or(json!(3))});
    }
    /// Selects another host, as a user switch on the touch panel does.
    pub fn select_host(&self, host_id_hex: &str) {
        lock(&self.state).list["conn_user"]["select"]["id"] = json!(host_id_hex);
    }
    /// The user taps this profile on the panel; 0x0200 answers with it while the selected host
    /// has it, otherwise with the host's first profile.
    pub fn select_profile(&self, prof_id: &str) {
        lock(&self.state).panel_profile = Some(prof_id.to_owned());
    }
    /// The profile 0x0200 answers with now, if any.
    pub fn panel_profile(&self) -> Option<Value> {
        panel_profile(&lock(&self.state))
    }
    /// The list as 0x0100 returns it now (profiles of the selected host).
    pub fn list(&self) -> Value {
        list_reply(&lock(&self.state))
    }
    /// Whether the scanner is in the pairing state (0x11 with flag 5, not yet finished).
    pub fn pairing(&self) -> bool {
        lock(&self.state).pairing
    }
    /// Answers 0x0110 with `ffffffff`.
    pub fn reject_list(&self) {
        lock(&self.state).reject_list = true;
    }
    /// A list whose network folders carry another (sealed) password is answered with
    /// `01010000`, as the iX1600 does when it cannot sign in.
    pub fn folder_password(&self, sealed: &str) {
        lock(&self.state).folder_password = Some(sealed.to_owned());
    }
    /// Answers 0x0200 (the profile selected on the panel) with `ffffffff`.
    pub fn reject_selected_profile(&self) {
        lock(&self.state).reject_selected = true;
    }
    /// After a successful 0x0110, every 0x0100 fails (`ffffffff`).
    pub fn fail_list_read_after_write(&self) {
        lock(&self.state).fail_read_after_write = true;
    }
    /// Accepts 0x0110 but keeps the profiles it had.
    pub fn forget_profiles(&self) {
        lock(&self.state).forget_profiles = true;
    }
    /// Delays the answer to 0x0110.
    pub fn delay_list_write(&self, d: Duration) {
        lock(&self.state).list_delay = Some(d);
    }
    /// Sends every frame one byte at a time.
    pub fn drip_replies(&self) {
        lock(&self.state).drip = true;
    }
    /// Every SCSI CDB received so far, in order.
    pub fn cdbs(&self) -> Vec<Vec<u8>> {
        lock(&self.state).cdbs.clone()
    }
    /// Every TCP frame received so far, as sent by the client, in order; `true` marks the scan
    /// channel, `false` the control channel.
    pub fn frames(&self) -> Vec<(bool, Vec<u8>)> {
        lock(&self.state).frames.clone()
    }
    /// Every control command received so far: command and, for 0x41, the sub-call.
    pub fn control_cmds(&self) -> Vec<(u32, Option<u16>)> {
        lock(&self.state).control_cmds.clone()
    }
    /// The most scan connections that were open at the same time.
    pub fn max_scan_connections(&self) -> usize {
        lock(&self.state).max_scan
    }
    /// Sheets still in the feeder.
    pub fn pages_left(&self) -> u32 {
        lock(&self.state).pages
    }
}

fn serve<F, Fut>(l: TcpListener, st: Shared, handler: F) -> JoinHandle<()>
where
    F: Fn(TcpStream, Shared) -> Fut + Send + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    tokio::spawn(async move {
        let mut conns = JoinSet::new(); // aborted when the acceptor is aborted
        while let Ok((s, _)) = l.accept().await {
            let _ = s.set_nodelay(true);
            conns.spawn(handler(s, st.clone()));
        }
    })
}

/// `u32 length, "ssNR", u32 0, u32 status`, then `body`.
fn server_frame(status: u32, body: &[u8]) -> Vec<u8> {
    let mut f = Vec::with_capacity(16 + body.len());
    f.extend_from_slice(&((16 + body.len()) as u32).to_be_bytes());
    f.extend_from_slice(&MAGIC);
    f.extend_from_slice(&[0; 4]);
    f.extend_from_slice(&status.to_be_bytes());
    f.extend_from_slice(body);
    f
}

async fn send(s: &mut TcpStream, st: &Shared, bytes: &[u8]) -> std::io::Result<()> {
    if !lock(st).drip {
        return s.write_all(bytes).await;
    }
    for b in bytes {
        s.write_all(&[*b]).await?;
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    Ok(())
}

async fn read_frame(s: &mut TcpStream, r: &mut FrameReader) -> Option<Vec<u8>> {
    let mut buf = vec![0u8; 65536];
    loop {
        if let Ok(Some(f)) = r.next_frame() {
            return Some(f);
        }
        let n = s.read(&mut buf).await.ok().filter(|&n| n > 0)?;
        r.push(&buf[..n]);
    }
}

fn selected(list: &Value) -> String {
    list["conn_user"]["select"]["id"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

fn list_reply(g: &State) -> Value {
    let sel = selected(&g.list);
    let mut out = serde_json::Map::new();
    // an iX1500's list as ScanSnap Home wrote it names no computers
    if !g.list["conn_user"].is_null() {
        out.insert("conn_user".into(), g.list["conn_user"].clone());
    }
    out.insert(
        "profiles".into(),
        g.profiles.get(&sel).cloned().unwrap_or(json!([])),
    );
    out.insert("version".into(), g.list["version"].clone());
    Value::Object(out)
}

/// The selected host's profile chosen on the panel, else its first one.
fn panel_profile(g: &State) -> Option<Value> {
    let list = g.profiles.get(&selected(&g.list))?.as_array()?;
    let chosen = g.panel_profile.as_deref();
    list.iter()
        .find(|p| chosen.is_some() && p["prof_id"].as_str() == chosen)
        .or_else(|| list.first())
        .cloned()
}

/// 20-byte reply carrying an error code in bytes 8..12, as the scanner sends it.
fn error_frame(code: u32) -> Vec<u8> {
    let mut f = server_frame(0, &[0; 4]);
    f[8..12].copy_from_slice(&code.to_be_bytes());
    f
}

/// 0x41 reply with JSON: BE n = JSON + 16, sub, 10 zeros, LE n = exact JSON length.
fn json_frame(sub: u16, json: &[u8]) -> Vec<u8> {
    let mut body = ((json.len() + 16) as u32).to_be_bytes().to_vec();
    body.extend_from_slice(&sub.to_be_bytes());
    body.extend_from_slice(&[0; 10]);
    body.extend_from_slice(&(json.len() as u32).to_le_bytes());
    body.extend_from_slice(json);
    server_frame(0, &body)
}

/// Handles 0x41 0x0100, 0x0110 and 0x0200; `None` for other subs.
async fn list_call(st: &Shared, sub: u16, f: &[u8]) -> Option<Vec<u8>> {
    match sub {
        0x0200 => {
            let g = lock(st);
            if g.reject_selected {
                return Some(error_frame(0xffff_ffff));
            }
            let profiles: Vec<Value> = panel_profile(&g).into_iter().collect();
            let v = json!({"profiles": profiles, "version": g.list["version"].clone()});
            drop(g);
            Some(json_frame(sub, v.to_string().as_bytes()))
        }
        0x0100 => {
            let g = lock(st);
            if g.fail_read_after_write && g.list_written {
                return Some(error_frame(0xffff_ffff));
            }
            let v = list_reply(&g);
            drop(g);
            Some(json_frame(sub, v.to_string().as_bytes()))
        }
        0x0110 => {
            let (pairing, reject, delay) = {
                let g = lock(st);
                (g.pairing, g.reject_list, g.list_delay)
            };
            if let Some(d) = delay {
                tokio::time::sleep(d).await;
            }
            if !pairing {
                return Some(error_frame(0xffff_fffe));
            }
            if reject {
                return Some(error_frame(0xffff_ffff));
            }
            let len = f
                .get(48..52)
                .map_or(0, |b| u32::from_le_bytes(b.try_into().unwrap_or_default()));
            let exact = lock(st).model == FakeModel::Ix1500;
            let len = if exact { len } else { len.saturating_sub(16) };
            let json = f.get(52..).unwrap_or_default();
            let json = &json[..json.len().min(len as usize)];
            let Ok(mut v) = serde_json::from_slice::<Value>(json) else {
                return Some(error_frame(0xffff_ffff));
            };
            let mut g = lock(st);
            for p in v["profiles"].as_array_mut().into_iter().flatten() {
                let Some(info) = p.get_mut("network_folder_info") else {
                    continue;
                };
                if !info["isRequestAuth"].is_i64() {
                    return Some(error_frame(0xffff_ffff));
                }
                if let Some(want) = &g.folder_password
                    && info["password"].as_str() != Some(want)
                {
                    // the code of an iX1600 stands behind the call's number, not in the head
                    let mut f = json_frame(sub, &[]);
                    f[24..28].copy_from_slice(&0x0101_0000u32.to_be_bytes());
                    return Some(f);
                }
                // what the scanner shows afterwards
                info["ip_address"] = json!("");
                info["isRequestAuth"] = json!(0);
            }
            if g.list["conn_user"].is_null() {
                g.list["conn_user"] = v["conn_user"].clone();
            }
            let sel = selected(&g.list);
            g.list["conn_user"]["users"] = v["conn_user"]["users"].clone();
            if !g.forget_profiles {
                g.profiles.insert(sel, v["profiles"].clone());
            }
            g.list_written = true;
            Some(json_frame(sub, &[]))
        }
        _ => None,
    }
}

fn greeting() -> Vec<u8> {
    server_frame(0, &[])
}

async fn control_conn(mut s: TcpStream, st: Shared) {
    let model = lock(&st).model;
    if model == FakeModel::Ix2500 {
        return; // the iX2500 refuses its legacy ports (snapctl docs/protocol.md section 1)
    }
    if matches!(model, FakeModel::Ix500 | FakeModel::Ix100) {
        return ix500::control_conn(s, st).await;
    }
    if model == FakeModel::Ix1300 {
        return ix1300::control_conn(s, st).await;
    }
    if send(&mut s, &st, &greeting()).await.is_err() {
        return;
    }
    let mut r = FrameReader::default();
    let Some(f) = read_frame(&mut s, &mut r).await else {
        return;
    };
    if f.len() < 12 {
        return;
    }
    let cmd = u32::from_be_bytes([f[8], f[9], f[10], f[11]]);
    let sub = (cmd == 0x41 && f.len() >= 38).then(|| u16::from_be_bytes([f[36], f[37]]));
    let (reject, not_selected, stalled) = {
        let mut g = lock(&st);
        g.frames.push((false, f.clone()));
        g.control_cmds.push((cmd, sub));
        (g.reject, g.not_selected, g.stall_control == Some(cmd))
    };
    if stalled {
        std::future::pending::<()>().await;
    }
    let reg_flag = f
        .get(36..40)
        .map_or(0, |b| u32::from_be_bytes(b.try_into().unwrap_or_default()));
    let model = lock(&st).model;
    if cmd == 0x11 && f.len() >= 52 {
        // host IP at body offset 12, host port at 18
        let ip = Ipv4Addr::new(f[44], f[45], f[46], f[47]);
        lock(&st).host = Some(SocketAddrV4::new(ip, u16::from_be_bytes([f[50], f[51]])));
    }
    // the iX1500 takes JSON calls whose LE length field is the JSON length itself
    if model == FakeModel::Ix1500 && cmd == 0x41 {
        let le = f
            .get(48..52)
            .map(|b| u32::from_le_bytes(b.try_into().unwrap_or_default()) as usize);
        if le != Some(f.len().saturating_sub(52)) {
            let _ = send(&mut s, &st, &error_frame(0xffff_ffff)).await;
            return;
        }
    }
    if cmd == 0x41 && sub == Some(0x0610) {
        lock(&st).profile_selected = true;
    }
    let reply = match cmd {
        // the panel's selection only blocks a normal connect, not the pairing registration
        0x11 if not_selected && reg_flag != 5 => {
            let mut f = server_frame(0x0100_0000, &[0; 4]);
            f[8..12].copy_from_slice(&0xffff_fff9u32.to_be_bytes());
            f
        }
        0x11 => {
            lock(&st).pairing = reg_flag == 5;
            server_frame(if reject { 0 } else { 0x0100_0000 }, &[0; 4])
        }
        0x41 if matches!(sub, Some(0x0100 | 0x0110 | 0x0200)) => {
            match list_call(&st, sub.unwrap_or_default(), &f).await {
                Some(r) => r,
                None => return,
            }
        }
        0x41 => {
            let mut body = vec![0, 0, 0, 0x10];
            body.extend_from_slice(&sub.unwrap_or(0).to_be_bytes());
            body.resize(20, 0);
            server_frame(0, &body)
        }
        0x13 => {
            let mut body = [0u8; 96];
            if model == FakeModel::Ix1500 {
                body[..17].copy_from_slice(b"iX1500-TEST000015");
            }
            server_frame(0, &body)
        }
        0x30 => server_frame(0, &[0; 16]),
        _ => {
            tokio::time::sleep(Duration::from_millis(200)).await;
            return; // 0x12 and unknown: no reply, then close
        }
    };
    let _ = send(&mut s, &st, &reply).await;
}

/// Counts an open scan connection for as long as it lives.
struct ScanConnGuard(Shared);

impl ScanConnGuard {
    fn new(st: &Shared) -> Self {
        let mut g = lock(st);
        g.open_scan += 1;
        g.max_scan = g.max_scan.max(g.open_scan);
        ScanConnGuard(st.clone())
    }
}

impl Drop for ScanConnGuard {
    fn drop(&mut self) {
        lock(&self.0).open_scan -= 1;
    }
}

async fn scan_conn(mut s: TcpStream, st: Shared) {
    let model = lock(&st).model;
    if model == FakeModel::Ix2500 {
        return;
    }
    if matches!(model, FakeModel::Ix500 | FakeModel::Ix100) {
        return ix500::scan_conn(s, st).await;
    }
    if model == FakeModel::Ix1300 {
        return ix1300::scan_conn(s, st).await;
    }
    let _guard = ScanConnGuard::new(&st);
    if send(&mut s, &st, &greeting()).await.is_err() {
        return;
    }
    let mut r = FrameReader::default();
    while let Some(f) = read_frame(&mut s, &mut r).await {
        if f.len() < 48 {
            continue;
        }
        let word = |o: usize| u32::from_be_bytes([f[o], f[o + 1], f[o + 2], f[o + 3]]) as usize;
        let (cdb_len, in_len) = (word(32).min(16), word(36));
        let cdb = f[48..(48 + cdb_len).min(f.len())].to_vec();
        if cdb.first() == Some(&0xD4) {
            lock(&st).mode_block = f.get(64..).map(<[u8]>::to_vec);
        }
        let (answer, hang_up, delay) = {
            let mut g = lock(&st);
            g.frames.push((true, f.clone()));
            let answer = scsi(&mut g, &cdb, in_len);
            let delay = g.feed_delay.filter(|_| cdb.first() == Some(&0xE0));
            (answer, std::mem::take(&mut g.hang_up), delay)
        };
        if hang_up {
            return;
        }
        if let Some(d) = delay {
            tokio::time::sleep(d).await;
        }
        let Some((status, data)) = answer else {
            continue; // stalled: stay silent, keep the connection
        };
        let mut body = vec![0u8; 24];
        body.extend_from_slice(&data);
        if send(&mut s, &st, &server_frame(status, &body))
            .await
            .is_err()
        {
            return;
        }
    }
}

/// Fake SCSI target; `None` = never answer.
fn scsi(st: &mut State, cdb: &[u8], in_len: usize) -> Option<(u32, Vec<u8>)> {
    let op = *cdb.first()?;
    st.cdbs.push(cdb.to_vec());
    if st.stall == Some(op) {
        return None;
    }
    if let Some((prefix, sense)) = &st.fail
        && cdb.starts_with(prefix)
    {
        st.pending_sense = Some(sense.to_vec());
        st.feeding = false;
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
            if let Some(code) = st.overlap_code {
                st.feeding = false;
                d[6] |= 0x01;
                d[7] = code;
            }
            if st.model == FakeModel::Ix1600 && st.button_at.is_some_and(|t| Instant::now() >= t) {
                if !st.pulse_only {
                    d[14] = 0x20;
                }
                if !st.pulse_done {
                    st.pulse_done = true;
                    d[4] |= 1;
                }
            }
            (0, d)
        }
        0xE0 if st.pages > 0 && st.jam_sheet == Some(st.sheets_fed + 1) => {
            st.jam_sheet = None;
            st.pending_sense = Some(JAM_SENSE.to_vec());
            st.feeding = false;
            (2, vec![])
        }
        0xE0 if st.pages > 0 => {
            st.pages -= 1;
            st.feeding = true;
            st.sheets_fed += 1;
            st.overlap_code = None;
            if st.overlap_sheet == Some(st.sheets_fed) {
                st.overlap_sheet = None;
                let detect = st
                    .mode_block
                    .as_ref()
                    .is_none_or(|b| b.get(4).is_some_and(|&v| v != 0));
                if detect {
                    st.overlap_code = Some(OVERLAP_CODE);
                }
            }
            if st.double_sheet == Some(st.sheets_fed) && st.pages > 0 {
                // the sheet behind it comes along
                st.pages -= 1;
            }
            for c in &mut st.counters {
                *c = c.saturating_add(1);
            }
            st.read_state = [(0, false); 2];
            st.last_side = None;
            (0, vec![])
        }
        0xE0 => {
            st.pending_sense = Some(FEEDER_EMPTY_SENSE.to_vec());
            st.feeding = false;
            if !st.refill.is_empty() {
                st.pages = st.refill[st.refill_next % st.refill.len()];
                st.refill_next += 1;
            }
            (2, vec![])
        }
        0x28 if cdb.get(2) == Some(&0x80) && st.short_info => (0, vec![0u8; 6]),
        0x28 if cdb.get(2) == Some(&0x80) => {
            let mut d = vec![0u8; 32];
            d[8..12].copy_from_slice(&st.image_size.0.to_be_bytes());
            d[12..16].copy_from_slice(&st.image_size.1.to_be_bytes());
            (0, d)
        }
        0x28 => {
            let chunk = cdb.get(11).copied().unwrap_or(0);
            let side = cdb.get(10).copied().unwrap_or(0).min(1);
            if side == 1 && st.drop_sheet == Some(st.sheets_fed) {
                st.drop_sheet = None;
                st.hang_up = true;
                return None;
            }
            if side == 0 && chunk == 0 && st.double_sheet == Some(st.sheets_fed) {
                st.double_sheet = None;
                let detect = st
                    .mode_block
                    .as_ref()
                    .is_none_or(|b| b.get(4).is_some_and(|&v| v != 0));
                if detect {
                    st.double_feed = true;
                    st.pending_sense = Some(DOUBLE_FEED_SENSE.to_vec());
                    st.feeding = false;
                    // CHECK CONDITION without image data
                    return Some((2, vec![]));
                }
            }
            let tag = (st.tag_pages && chunk == 0).then(|| page_tag(st.sheets_fed, side));
            // Expected: the other unfinished side after each chunk, and the side's next chunk.
            let other = 1 - side;
            let expected_side = match st.last_side {
                Some(l) if !st.read_state[usize::from(1 - l)].1 => 1 - l,
                Some(l) => l,
                None => 0,
            };
            if side != expected_side && !st.read_state[usize::from(other)].1
                || st.read_state[usize::from(side)].0 != chunk
            {
                st.out_of_order += 1;
            }
            st.last_side = Some(side);
            if !st.images.is_empty() {
                let i = (st.sheets_fed.saturating_sub(1) as usize * 2 + usize::from(side))
                    % st.images.len();
                st.read_state[usize::from(side)] = (chunk + 1, true);
                let mut d = vec![side, chunk];
                d.extend_from_slice(&st.images[i]);
                if let Some(tag) = tag {
                    d.splice(4..4, tag);
                }
                st.pending_sense = Some(EOM_SENSE.to_vec());
                return Some((2, d));
            }
            let chunks = if side == 1 {
                st.jpeg_chunks_back.unwrap_or(st.jpeg_chunks)
            } else {
                st.jpeg_chunks
            };
            let last = chunk + 1 >= chunks;
            st.read_state[usize::from(side)] = (chunk + 1, last);
            let mut d = vec![side, chunk];
            if chunk == 0 {
                match st.sof_height {
                    Some(h) => {
                        d.extend_from_slice(&[0xff, 0xd8, 0xff, 0xc0, 0x00, 0x11, 0x08]);
                        d.extend_from_slice(&h.to_be_bytes());
                        d.extend_from_slice(&2608u16.to_be_bytes());
                        d.extend_from_slice(&[3, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1]);
                    }
                    None => d.extend_from_slice(&[0xff, 0xd8, 0xff, 0xe0]),
                }
            }
            if let Some(tag) = tag {
                d.splice(4..4, tag);
            }
            d.extend_from_slice(&[0x11 + chunk; 32]);
            if !last {
                return Some((0, d));
            }
            d.extend_from_slice(&[0xff, 0xd9]);
            st.pending_sense = Some(EOM_SENSE.to_vec());
            (2, d)
        }
        // standard INQUIRY: made-up vendor and firmware, the model played
        0x12 if cdb.get(1) == Some(&0) => {
            let mut d = vec![0u8; in_len.max(36)];
            d[8..16].copy_from_slice(b"FAKE    ");
            d[16..32].copy_from_slice(match st.model {
                FakeModel::Ix1500 => b"ScanSnap iX1500 ",
                _ => b"ScanSnap iX1600 ",
            });
            d[32..36].copy_from_slice(b"0T00");
            (0, d)
        }
        0xF1 if st.model == FakeModel::Ix1500 => {
            st.pending_sense = Some(INVALID_SENSE.to_vec());
            (2, vec![])
        }
        0xD5 if st.model == FakeModel::Ix1500 && cdb.get(3) == Some(&1) && !st.profile_selected => {
            st.pending_sense = Some(NOT_SELECTED_SENSE.to_vec());
            (2, vec![])
        }
        0x03 => (0, st.pending_sense.take().unwrap_or_else(|| vec![0; 18])),
        // page counters: three big-endian u32, then zero bytes up to the 32 asked for
        0xD9 => match &st.counter_reply {
            Some(bytes) => (0, bytes.clone()),
            None => {
                let mut d: Vec<u8> = st.counters.iter().flat_map(|c| c.to_be_bytes()).collect();
                d.resize(in_len.max(12), 0);
                (0, d)
            }
        },
        0xD5 => (0, vec![0; 8]),
        0xD6 => {
            // seen on an iX1600: the rest of the stack goes through, its pages nowhere
            if std::mem::take(&mut st.feeding) {
                for c in &mut st.counters {
                    *c = c.saturating_add(st.pages);
                }
                st.pages = 0;
            }
            st.double_feed = false;
            st.button_at = None;
            st.pulse_done = false;
            st.profile_selected = false;
            (0, vec![])
        }
        _ => (0, vec![]),
    })
}

/// Sends the iX1500's Scan button notice for one press to the registered host, three times
/// (scansnack `docs/protocol-ix1500.md`, "Scan button on the touch panel": 0.5 s apart; 50 ms
/// here), after `d`. Without a registration nothing is sent, as the real one notifies only the
/// selected host.
async fn notify_button(st: Shared, d: Duration) {
    tokio::time::sleep(d).await;
    let (host, counter) = {
        let mut g = lock(&st);
        g.presses = g.presses.wrapping_add(1);
        (g.host, g.presses)
    };
    let (Some(host), Ok(sock)) = (host, UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await) else {
        return;
    };
    let notice = button_notice(counter, Ipv4Addr::LOCALHOST, [0x02, 0, 0, 0, 0, 0x15]);
    for i in 0..3 {
        if i > 0 {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let _ = sock.send_to(&notice, host).await;
    }
}

const TAG: &[u8] = b"lectoscan-fake sheet ";

/// A JPEG comment segment (FF FE) naming the sheet and side.
fn page_tag(sheet: u32, side: u8) -> Vec<u8> {
    let side = if side == 1 { "back" } else { "front" };
    let mut text = TAG.to_vec();
    text.extend_from_slice(format!("{sheet} {side}").as_bytes());
    let mut seg = vec![0xff, 0xfe];
    seg.extend_from_slice(&((text.len() + 2) as u16).to_be_bytes());
    seg.extend_from_slice(&text);
    seg
}

/// The tags ([`FakeHandle::tag_pages`]) found in `bytes` (a page, a PDF, a JPEG file) in the
/// order they appear: sheet number and whether it is the back side.
pub fn page_tags(bytes: &[u8]) -> Vec<(u32, bool)> {
    let mut out = Vec::new();
    let mut rest = bytes;
    while let Some(i) = rest.windows(TAG.len()).position(|w| w == TAG) {
        rest = &rest[i + TAG.len()..];
        let end = rest
            .iter()
            .position(|b| !(b.is_ascii_alphanumeric() || *b == b' '))
            .unwrap_or(rest.len());
        let text = String::from_utf8_lossy(&rest[..end]);
        let mut words = text.split(' ');
        if let (Some(Ok(sheet)), Some(side)) = (words.next().map(str::parse), words.next()) {
            out.push((sheet, side.starts_with("back")));
        }
    }
    out
}

async fn discovery(udp: UdpSocket, ep: Endpoint, state: Shared) {
    let mut buf = [0u8; 2048];
    while let Ok((n, from)) = udp.recv_from(&mut buf).await {
        let Some(tag) = buf[..n].get(..4).and_then(|t| <[u8; 4]>::try_from(t).ok()) else {
            continue;
        };
        let replies: Vec<Vec<u8>> = {
            let mut st = lock(&state);
            if st.mute {
                continue;
            }
            // the iX1300's keep-alive is answered only to the holder of its reservation
            let keepalive = (st.model == FakeModel::Ix1300)
                .then(|| ix1300::keepalive(&mut st, &buf[..n], from))
                .flatten();
            if let Some(r) = keepalive {
                vec![r].into_iter().filter(|r| !r.is_empty()).collect()
            } else {
                st.probes.push(tag);
                st.replies
                    .iter()
                    .filter(|r| r.answers() == tag)
                    .map(|r| match r {
                        FakeReply::Ix2500 => {
                            let sel = st.v2_selected();
                            lectoscan_proto::ix2500::discovery_reply(
                                ix2500::SERIAL,
                                ix2500::MAC,
                                sel,
                            )
                        }
                        // the fake iX500/iX100 names who is registered
                        FakeReply::Ix500 | FakeReply::Ix100
                            if matches!(st.model, FakeModel::Ix500 | FakeModel::Ix100) =>
                        {
                            ix500::discovery_reply(&st, &ep, &buf[..n])
                        }
                        _ => r.bytes(&ep),
                    })
                    .collect()
            }
        };
        for r in replies {
            let _ = udp.send_to(&r, from).await;
        }
    }
}
