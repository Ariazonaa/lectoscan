//! The ScanSnap iX1300 over Wi-Fi: the newer layout of the `VENS` dialect.
//!
//! Every fact here comes from two open-source projects, both tested by their authors on a real
//! iX1300, and names its place there:
//!
//! - ix1300-wifi (MIT, <https://github.com/zer0pwned/ix1300-wifi>), `PROTOCOL.md` at commit
//!   `22b4592`: cited as "PROTOCOL.md 5.3" (its section numbers). Its marks `[HW]` (tested on
//!   firmware 0J00) and `[NV]` (not verified) are repeated where a value is `[NV]`.
//! - scansnap-vens (Apache-2.0 OR MIT, <https://github.com/P4suta/scansnap-vens>) at commit
//!   `8c8c312`: cited by file, e.g. "vens-core `status.rs`".
//!
//! In short: no user list, no touch panel and no pairing of our own. The scanner keeps one
//! registered host ID (written by ScanSnap Home's setup); Lectoscan reads it with `C2` (which
//! works before a reservation) and reserves the scanner with it, as scansnap-vens does
//! (`docs/adr/reuse-the-registered-host-identifier.md`). The reservation on TCP 53219 ("Port2")
//! carries the UDP port the Scan button notices go to; a keep-alive every 15 s holds it. SCSI
//! commands travel on TCP 53218 ("Port1") in 64-byte frames. Every frame starts with the key
//! `VENS`; integers are big endian.
//!
//! Not built (unknown or not needed yet): a scanner password (the reservation's password field
//! is documented only as a flag), registering an own host ID over Wi-Fi (`DC` ops 0 and 3 are
//! `[NV]`), the long page mode (mutual READ), stopping in the middle of a stack (`D8`, `E0`,
//! `D6` feeds the rest out unscanned), the auto power-off time (`E6`), TLS.

use std::net::Ipv4Addr;

use crate::scsi::Sense;

/// The key at the start of every `VENS` datagram and at offset 4 of every TCP frame
/// (PROTOCOL.md 4).
pub const MAGIC: [u8; 4] = *b"VENS";
/// The interface version of the iX1300 (PROTOCOL.md 4).
pub const INTERFACE_VERSION: u16 = 0x0010;
/// The trigger port ScanSnap Home and ix1300-wifi use by default (PROTOCOL.md 4).
pub const TRIGGER_PORT: u16 = 55265;
/// The reservation timeout in seconds sent in the reservation (PROTOCOL.md 5.3: "the service
/// uses 30"; vens-core `control.rs` `TIMEOUT_SECONDS`).
pub const RESERVE_TIMEOUT_S: u8 = 30;
/// Seconds between two keep-alive rounds (PROTOCOL.md 5.3; vens-core `keepalive.rs`).
pub const KEEPALIVE_EVERY_S: u64 = 15;
/// Keep-alive datagrams per round at most, half a second apart, until the scanner answers
/// (PROTOCOL.md 5.3: the scanner's Wi-Fi uses power save; vens-core `keepalive.rs`).
pub const KEEPALIVE_TRIES: u8 = 3;

/// Length of the search and keep-alive datagram.
pub const PROBE_LEN: usize = 32;
/// Length of the search reply.
pub const REPLY_LEN: usize = 144;
/// Length of the scanner's answer to a keep-alive.
pub const KEEPALIVE_REPLY_LEN: usize = 12;
/// Length of the greeting on Port1 and Port2.
pub const GREETING_LEN: usize = 16;
/// Length of the reservation.
pub const RESERVE_LEN: usize = 128;
/// Length of the reply to a reservation.
pub const RESERVE_REPLY_LEN: usize = 20;
/// Length of the release.
pub const RELEASE_LEN: usize = 32;
/// Length of the reply to a release.
pub const RELEASE_REPLY_LEN: usize = 16;
/// Length of a Port1 request header (before the data-out bytes).
pub const REQUEST_HEADER: usize = 64;
/// Length of a Port1 reply header (before the data-in bytes).
pub const REPLY_HEADER: usize = 40;
/// Length of a trigger datagram (Scan button and power events).
pub const TRIGGER_LEN: usize = 48;
/// Length of the `C2` status that carries the registered host ID.
pub const STATUS_LEN: usize = 0x30;
/// Allocation length of each image `READ` (PROTOCOL.md 8.3: `30 00 00`).
pub const READ_LEN: u32 = 0x30_0000;
/// Bytes a Port1 reply may carry beyond the data-in length asked for, such as the 2-byte page
/// and sequence prefix of a `READ` (PROTOCOL.md 7.2; ix1300-wifi `protocol.py` `REPLY_SLACK`).
pub const REPLY_SLACK: usize = 64;
/// A host ID that is not set (PROTOCOL.md 2.1: `FF..FF` = no ID).
pub const NO_HOST_ID: [u8; 8] = [0xFF; 8];

/// The search (`keepalive` false) or keep-alive datagram (PROTOCOL.md 5.1): key, BE32 0 or 1,
/// host IPv4, host MAC, 0 at 20 (the scanner accepts 0 and the trigger port minus 1; scansnap-vens
/// sends 0, vens-core `discovery.rs`), interface version at 24.
pub fn probe(keepalive: bool, host_ip: Ipv4Addr, host_mac: [u8; 6]) -> [u8; PROBE_LEN] {
    let mut b = [0u8; PROBE_LEN];
    b[0..4].copy_from_slice(&MAGIC);
    b[4..8].copy_from_slice(&u32::from(keepalive).to_be_bytes());
    b[8..12].copy_from_slice(&host_ip.octets());
    b[12..18].copy_from_slice(&host_mac);
    b[24..26].copy_from_slice(&INTERFACE_VERSION.to_be_bytes());
    b
}

/// Whether `b` is the scanner's answer to a keep-alive: 12 bytes, key, `80 01` at 4
/// (PROTOCOL.md 5.1; vens-core `discovery.rs` `KeepaliveReply`). It goes only to the host that
/// holds the reservation.
pub fn is_keepalive_reply(b: &[u8]) -> bool {
    b.len() == KEEPALIVE_REPLY_LEN && b[0..4] == MAGIC && b[4..6] == [0x80, 0x01]
}

/// The keep-alive answer (for the test scanner).
pub fn keepalive_reply() -> [u8; KEEPALIVE_REPLY_LEN] {
    let mut b = [0u8; KEEPALIVE_REPLY_LEN];
    b[0..4].copy_from_slice(&MAGIC);
    b[4..6].copy_from_slice(&[0x80, 0x01]);
    b
}

/// What the search reply tells beyond what every dialect has (PROTOCOL.md 5.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReplyInfo {
    /// The scanner asks for a password (+12 not 0).
    pub password: bool,
    /// Device status +38 (2 = busy with a USB host or with an old job).
    pub device_status: u16,
    /// Host ID of the last owner of the reservation (+124). Not always the registered one
    /// (scansnap-vens `docs/scan-rules.md`, "Before a scan").
    pub last_owner: [u8; 8],
}

/// Reads [`ReplyInfo`] from a 144-byte `VENS` search reply; `None` for other datagrams and for a
/// reply marked not valid (`FFFF` at 6; PROTOCOL.md 5.2).
pub fn reply_info(b: &[u8]) -> Option<ReplyInfo> {
    if b.len() < REPLY_LEN || b[0..4] != MAGIC || b[6..8] == [0xFF, 0xFF] {
        return None;
    }
    Some(ReplyInfo {
        password: b[12..16] != [0; 4],
        device_status: u16::from_be_bytes([b[38], b[39]]),
        last_owner: b[124..132].try_into().ok()?,
    })
}

/// A made-up search reply of an iX1300 at `ip` (for the test scanner): the layout of PROTOCOL.md
/// 5.2, ports as given, device and product name, the serial number, no password.
pub fn discovery_reply(
    ip: Ipv4Addr,
    port1: u16,
    port2: u16,
    mac: [u8; 6],
    serial: &str,
) -> Vec<u8> {
    let mut r = vec![0u8; REPLY_LEN];
    r[0..4].copy_from_slice(&MAGIC);
    r[16..20].copy_from_slice(&ip.octets());
    r[20..24].copy_from_slice(&u32::from(port1).to_be_bytes());
    r[24..28].copy_from_slice(&u32::from(port2).to_be_bytes());
    r[28..34].copy_from_slice(&mac);
    let name = format!("iX1300-{serial}");
    let name = &name.as_bytes()[..name.len().min(64)];
    r[40..40 + name.len()].copy_from_slice(name);
    r[104..119].copy_from_slice(b"ScanSnap iX1300");
    let serial = &serial.as_bytes()[..serial.len().min(12)];
    r[132..132 + serial.len()].copy_from_slice(serial);
    r
}

/// The 16-byte greeting on Port1 and Port2: BE32 0x10, key, BE32 status 0, BE32 0 (PROTOCOL.md
/// 4).
pub fn greeting() -> [u8; GREETING_LEN] {
    let mut b = [0u8; GREETING_LEN];
    b[0..4].copy_from_slice(&(GREETING_LEN as u32).to_be_bytes());
    b[4..8].copy_from_slice(&MAGIC);
    b
}

/// Whether `b` is an accepting greeting: 16 bytes, length 16, key, status 0, four zero bytes at
/// the end (vens-core `control.rs` `Greeting::decode`).
pub fn greeting_ok(b: &[u8]) -> bool {
    b.len() == GREETING_LEN && b == greeting()
}

/// The fields of a reservation (PROTOCOL.md 5.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reserve {
    /// Host MAC (+16).
    pub host_mac: [u8; 6],
    /// Host IPv4 (+44).
    pub host_ip: Ipv4Addr,
    /// UDP port on the host the trigger datagrams go to (+48).
    pub trigger_port: u16,
    /// The registered host ID (+108).
    pub host_id: [u8; 8],
    /// Local time: year, month, day, hour, minute, second (+100).
    pub local_time: (u16, u8, u8, u8, u8, u8),
    /// Signed offset from UTC in seconds (+116; ix1300-wifi `protocol.py` sends `tm_gmtoff`, east
    /// of UTC positive; scansnap-vens sends UTC with 0: the scanner took both).
    pub utc_offset_s: i32,
}

/// The 128-byte reservation in mode 0 (normal scan), no password (PROTOCOL.md 5.3; vens-core
/// `control.rs` `Reserve::encode`).
pub fn reserve(r: &Reserve) -> [u8; RESERVE_LEN] {
    let mut b = [0u8; RESERVE_LEN];
    b[0..4].copy_from_slice(&(RESERVE_LEN as u32).to_be_bytes());
    b[4..8].copy_from_slice(&MAGIC);
    b[8..12].copy_from_slice(&0x11u32.to_be_bytes());
    b[16..22].copy_from_slice(&r.host_mac);
    b[32..34].copy_from_slice(&INTERFACE_VERSION.to_be_bytes());
    b[34] = RESERVE_TIMEOUT_S;
    // +36 mode 0 (normal scan), +40 password flag 0
    b[44..48].copy_from_slice(&r.host_ip.octets());
    b[48..52].copy_from_slice(&u32::from(r.trigger_port).to_be_bytes());
    let (y, mo, d, h, mi, s) = r.local_time;
    b[100..102].copy_from_slice(&y.to_be_bytes());
    b[102..107].copy_from_slice(&[mo, d, h, mi, s]);
    b[108..116].copy_from_slice(&r.host_id);
    b[116..120].copy_from_slice(&r.utc_offset_s.to_be_bytes());
    b
}

/// The 32-byte release, force flag 0 (PROTOCOL.md 5.4; vens-core `control.rs` `Release`).
pub fn release(host_mac: [u8; 6]) -> [u8; RELEASE_LEN] {
    let mut b = [0u8; RELEASE_LEN];
    b[0..4].copy_from_slice(&(RELEASE_LEN as u32).to_be_bytes());
    b[4..8].copy_from_slice(&MAGIC);
    b[8..12].copy_from_slice(&0x12u32.to_be_bytes());
    b[16..22].copy_from_slice(&host_mac);
    b
}

/// The signed result of a reservation or release reply of `len` bytes (key at 4, BE32 result at
/// 8, declared length at 0 equal to `len`); `None` for anything else (vens-core `control.rs`
/// `reply_status`).
pub fn reply_result(b: &[u8], len: usize) -> Option<i32> {
    if b.len() != len || b[4..8] != MAGIC || b[0..4] != (len as u32).to_be_bytes() {
        return None;
    }
    Some(i32::from_be_bytes([b[8], b[9], b[10], b[11]]))
}

/// A reservation or release reply with `result` (for the test scanner).
pub fn result_reply(len: usize, result: i32) -> Vec<u8> {
    let mut b = vec![0u8; len];
    b[0..4].copy_from_slice(&(len as u32).to_be_bytes());
    b[4..8].copy_from_slice(&MAGIC);
    b[8..12].copy_from_slice(&result.to_be_bytes());
    b
}

/// Why the scanner refused a reservation (PROTOCOL.md 5.3, result table).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// -1, general error.
    General,
    /// -2, a password is necessary.
    PasswordNeeded,
    /// -3, wrong password.
    WrongPassword,
    /// -4, occupied by a different host, or busy after a USB scan command (`[HW]`).
    Occupied,
    /// -5, interface version not supported.
    Version,
    /// -6, host ID not registered (`[HW]`).
    NotRegistered,
    /// -7, host ID not valid.
    InvalidId,
    /// -8, sequence error.
    Sequence,
    /// -9, USB mode error.
    UsbMode,
    /// Any other negative result.
    Other(i32),
}

impl Refusal {
    /// The refusal for a non-zero result; `None` for 0 (accepted).
    pub fn of(result: i32) -> Option<Refusal> {
        Some(match result {
            0 => return None,
            -1 => Refusal::General,
            -2 => Refusal::PasswordNeeded,
            -3 => Refusal::WrongPassword,
            -4 => Refusal::Occupied,
            -5 => Refusal::Version,
            -6 => Refusal::NotRegistered,
            -7 => Refusal::InvalidId,
            -8 => Refusal::Sequence,
            -9 => Refusal::UsbMode,
            other => Refusal::Other(other),
        })
    }

    /// Plain English text, as PROTOCOL.md 5.3 names the result.
    pub fn text(self) -> String {
        match self {
            Refusal::General => "general error (-1)".into(),
            Refusal::PasswordNeeded => "password necessary (-2)".into(),
            Refusal::WrongPassword => "wrong password (-3)".into(),
            Refusal::Occupied => "occupied by another computer (-4)".into(),
            Refusal::Version => "interface version not supported (-5)".into(),
            Refusal::NotRegistered => "host ID not registered (-6)".into(),
            Refusal::InvalidId => "host ID not valid (-7)".into(),
            Refusal::Sequence => "sequence error (-8)".into(),
            Refusal::UsbMode => "USB mode error (-9)".into(),
            Refusal::Other(n) => format!("result {n}"),
        }
    }
}

/// A Port1 request: the 64-byte header, then `out` (PROTOCOL.md 7.1; vens-core `command.rs`
/// `Request::encode`): BE32 total length, key, BE32 1 (one CDB), host MAC at 16, host IPv4 at
/// 24, BE32 CDB length at 32, BE32 data-in length at 36, BE32 data-out length at 40, the CDB at
/// 48. The other bytes are 0, as in the recordings of scansnap-vens.
///
/// # Panics
/// If `cdb` is empty or longer than 16 bytes, or `out` longer than 4 GiB.
pub fn scsi_frame(
    cdb: &[u8],
    in_len: u32,
    out: &[u8],
    host_mac: [u8; 6],
    host_ip: Ipv4Addr,
) -> Vec<u8> {
    assert!(
        !cdb.is_empty() && cdb.len() <= 16,
        "CDB must be 1..=16 bytes"
    );
    let out_len = u32::try_from(out.len()).expect("out data too large");
    let mut f = vec![0u8; REQUEST_HEADER];
    f[0..4].copy_from_slice(&(REQUEST_HEADER as u32 + out_len).to_be_bytes());
    f[4..8].copy_from_slice(&MAGIC);
    f[8..12].copy_from_slice(&1u32.to_be_bytes());
    f[16..22].copy_from_slice(&host_mac);
    f[24..28].copy_from_slice(&host_ip.octets());
    f[32..36].copy_from_slice(&(cdb.len() as u32).to_be_bytes());
    f[36..40].copy_from_slice(&in_len.to_be_bytes());
    f[40..44].copy_from_slice(&out_len.to_be_bytes());
    f[48..48 + cdb.len()].copy_from_slice(cdb);
    f.extend_from_slice(out);
    f
}

/// The header of a Port1 reply (PROTOCOL.md 7.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReplyHeader {
    /// BE32 total length (header and data).
    pub total: u32,
    /// BE32 frame status at 8 (0 = OK).
    pub frame_status: u32,
    /// BE32 SCSI status at 12: 0 good, 2 CHECK CONDITION, 8 busy.
    pub scsi_status: u32,
}

/// SCSI status: good.
pub const GOOD: u32 = 0;
/// SCSI status: CHECK CONDITION (ask `REQUEST SENSE`).
pub const CHECK_CONDITION: u32 = 2;
/// SCSI status: busy (send the same command again after a short pause; PROTOCOL.md 8.1).
pub const BUSY: u32 = 8;

/// Reads a Port1 reply header; `None` if `b` is shorter than 40 bytes, the key is wrong or the
/// length is below the header.
pub fn parse_reply_header(b: &[u8]) -> Option<ReplyHeader> {
    if b.len() < REPLY_HEADER || b[4..8] != MAGIC {
        return None;
    }
    let be = |o: usize| u32::from_be_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]);
    let total = be(0);
    (total as usize >= REPLY_HEADER).then(|| ReplyHeader {
        total,
        frame_status: be(8),
        scsi_status: be(12),
    })
}

/// A Port1 reply with `scsi_status` and `data` (for the test scanner).
pub fn reply_frame(scsi_status: u32, data: &[u8]) -> Vec<u8> {
    let mut f = vec![0u8; REPLY_HEADER];
    f[0..4].copy_from_slice(&((REPLY_HEADER + data.len()) as u32).to_be_bytes());
    f[4..8].copy_from_slice(&MAGIC);
    f[12..16].copy_from_slice(&scsi_status.to_be_bytes());
    f.extend_from_slice(data);
    f
}

/// Where the paper waits before a job (PROTOCOL.md 2.1 and 8.9; vens-core `status.rs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaperPath {
    /// Paper in the top chute (the U-turn path: a stack, long paper).
    TopChute,
    /// One sheet in the front slot (the return path; it comes back out at the front).
    FrontSlot,
    /// No paper.
    Empty,
}

/// The `C2` status of the iX1300 (PROTOCOL.md 2.1; vens-core `status.rs`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HwStatus(pub Vec<u8>);

impl HwStatus {
    fn bit(&self, byte: usize, mask: u8) -> bool {
        self.0.get(byte).is_some_and(|b| b & mask != 0)
    }

    /// Paper at the feed sensor: byte 2 bit 7 (also set for the front slot).
    pub fn feed_sensor(&self) -> bool {
        self.bit(2, 0x80)
    }

    /// The top chute is empty: byte 3 bit 7.
    pub fn chute_empty(&self) -> bool {
        self.bit(3, 0x80)
    }

    /// Paper at the exit sensor: byte 3 bit 0. Can stay set with no paper (after a halt), so it
    /// never stands alone (PROTOCOL.md 2.1).
    pub fn exit_sensor(&self) -> bool {
        self.bit(3, 0x01)
    }

    /// Where the paper is, by the rules of PROTOCOL.md 2.1 (valid only before the first sheet:
    /// the scanner pulls the next sheets into the path early). A reply too short for byte 3 is
    /// taken as the top chute: then `E0` decides (ix1300-wifi `daemon.py` `paper_path`).
    pub fn paper(&self) -> PaperPath {
        if self.0.len() < 4 || !self.chute_empty() {
            PaperPath::TopChute
        } else if self.feed_sensor() {
            PaperPath::FrontSlot
        } else {
            PaperPath::Empty
        }
    }

    /// The registered host ID (bytes 0x20..0x28), `None` when not set (`FF..FF`) or when the
    /// reply is shorter than 0x30 bytes.
    pub fn host_id(&self) -> Option<[u8; 8]> {
        if self.0.len() < STATUS_LEN {
            return None;
        }
        let id: [u8; 8] = self.0[0x20..0x28].try_into().ok()?;
        (id != NO_HOST_ID).then_some(id)
    }

    /// The status as the rest of Lectoscan reads it ([`crate::Status`]): the button bits (byte 4)
    /// and the host ID are cleared. The iX1300 sends the Scan button as a trigger datagram, and
    /// over the network its status bits for the button did not change (PROTOCOL.md 2.1).
    pub fn for_app(&self) -> crate::Status {
        let mut d = self.0.clone();
        // the app takes byte 3 bit 7 clear as "paper in the feeder" (iX1600 rule); on the iX1300
        // that bit only means "top chute empty", so a sheet in the front slot would go unseen
        // (GitHub issue #3: starting on paper missed the front slot)
        if self.paper() == PaperPath::FrontSlot
            && let Some(b) = d.get_mut(3)
        {
            *b &= !0x80;
        }
        if let Some(b) = d.get_mut(4) {
            *b &= !0x21;
        }
        if let Some(b) = d.get_mut(14) {
            *b &= !0x20;
        }
        if let Some(id) = d.get_mut(0x20..0x28) {
            id.fill(0);
        }
        crate::Status(d)
    }
}

/// A `C2` reply of the test scanner: paper in the chute or the front slot, the host ID.
pub fn status_reply(path: PaperPath, host_id: Option<[u8; 8]>) -> Vec<u8> {
    let mut d = vec![0u8; STATUS_LEN];
    match path {
        PaperPath::TopChute => d[2] = 0x80,
        // PROTOCOL.md 2.1: one A4 sheet in the front slot gave byte 2 = 80, byte 3 = 81
        PaperPath::FrontSlot => {
            d[2] = 0x80;
            d[3] = 0x81;
        }
        PaperPath::Empty => d[3] = 0x80,
    }
    d[0x20..0x28].copy_from_slice(&host_id.unwrap_or(NO_HOST_ID));
    d
}

/// A trigger event code (PROTOCOL.md 6).
pub mod code {
    /// The Scan button (`[HW]`).
    pub const SCAN: u32 = 0x01;
    /// Stop (`[NV]`).
    pub const STOP: u32 = 0x02;
    /// Cancel (`[NV]`).
    pub const CANCEL: u32 = 0x03;
    /// Power off (`[HW]`).
    pub const POWER_OFF: u32 = 0x10;
    /// Forced release (`[NV]`).
    pub const FORCED_RELEASE: u32 = 0x11;
    /// Release request (`[NV]`).
    pub const RELEASE_REQUEST: u32 = 0x12;
    /// Power off in 5 minutes (`[HW]`).
    pub const POWER_OFF_SOON: u32 = 0x20;
    /// Power on (`[NV]`).
    pub const POWER_ON: u32 = 0x30;
}

/// A trigger datagram (PROTOCOL.md 6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TriggerEvent {
    /// The event code (see [`code`]).
    pub code: u32,
    /// A long press of the Scan button: byte 14 bit 5.
    pub long_press: bool,
    /// Sequence number (byte 16, 1..255): the three copies of one event carry the same.
    pub seq: u8,
}

/// Reads a trigger datagram: exactly 48 bytes, the key at 4, a sequence number other than 0
/// (vens-core `trigger.rs` `ButtonEvent::decode`); `None` for anything else.
pub fn parse_trigger(b: &[u8]) -> Option<TriggerEvent> {
    if b.len() != TRIGGER_LEN || b[4..8] != MAGIC || b[16] == 0 {
        return None;
    }
    Some(TriggerEvent {
        code: u32::from_be_bytes([b[8], b[9], b[10], b[11]]),
        long_press: b[14] & 0x20 != 0,
        seq: b[16],
    })
}

/// A trigger datagram (for the test scanner).
pub fn trigger(code: u32, seq: u8, long_press: bool) -> [u8; TRIGGER_LEN] {
    let mut b = [0u8; TRIGGER_LEN];
    b[0..4].copy_from_slice(&(TRIGGER_LEN as u32).to_be_bytes());
    b[4..8].copy_from_slice(&MAGIC);
    b[8..12].copy_from_slice(&code.to_be_bytes());
    if long_press {
        b[14] = 0x20;
    }
    b[16] = seq;
    b
}

/// Tells the first copy of a trigger event from its repeats: the scanner sends each event three
/// times with one sequence number, a copy can come late (during a scan), so the last 16 sequence
/// numbers are kept per code and no time limit is used (PROTOCOL.md 6, "Rules"; vens-core
/// `trigger.rs` `RecentPresses`).
#[derive(Debug, Default, Clone)]
pub struct Repeats {
    seen: Vec<(u32, std::collections::VecDeque<u8>)>,
}

impl Repeats {
    /// Whether `e` is new (and remembers it).
    pub fn first(&mut self, e: &TriggerEvent) -> bool {
        let i = match self.seen.iter().position(|(c, _)| *c == e.code) {
            Some(i) => i,
            None => {
                self.seen.push((e.code, Default::default()));
                self.seen.len() - 1
            }
        };
        let recent = &mut self.seen[i].1;
        if recent.contains(&e.seq) {
            return false;
        }
        if recent.len() == 16 {
            recent.pop_front();
        }
        recent.push_back(e.seq);
        true
    }
}

/// The two windows (sides) of a sheet (PROTOCOL.md 8.3: `WW` 0x00 front, 0x80 back).
pub fn window(back: bool) -> u8 {
    if back { 0x80 } else { 0x00 }
}

/// The page ID of a side: twice the 0-based sheet index, plus 1 for the back, modulo 256
/// (PROTOCOL.md 8.3; vens-core `scan.rs` `SheetIndex::page`).
pub fn page_id(sheet_index: u32, back: bool) -> u8 {
    (sheet_index.wrapping_mul(2).wrapping_add(u32::from(back)) & 0xFF) as u8
}

/// Command descriptor blocks of the scan job (PROTOCOL.md 8.1, 8.3, 8.4; vens-core `scan.rs`).
pub mod cdb {
    /// INQUIRY, 0x60 bytes (works without a reservation; PROTOCOL.md 7.3).
    pub fn inquiry() -> [u8; 6] {
        [0x12, 0, 0, 0, 0x60, 0]
    }
    /// GET HW STATUS (`C2`) of 0x30 bytes, with the registered host ID (PROTOCOL.md 2.1; works
    /// without a reservation, 7.3).
    pub fn status() -> [u8; 10] {
        [0xC2, 0, 0, 0, 0, 0, 0, 0, 0x30, 0]
    }
    /// Cancel read (`D8`): the first command of a job.
    pub fn cancel_read() -> [u8; 6] {
        [0xD8, 0, 0, 0, 0, 0]
    }
    /// Pre-read settings (`E9`), 32 bytes out.
    pub fn pre_read() -> [u8; 10] {
        [0xE9, 0, 0, 0, 0, 0, 0, 0x20, 0, 0]
    }
    /// Scan parameters (`D4`), 0x50 bytes out.
    pub fn params() -> [u8; 6] {
        [0xD4, 0, 0, 0, 0x50, 0]
    }
    /// Start job (`D5`): 8 zero bytes out, 8 bytes in.
    pub fn start_job() -> [u8; 6] {
        [0xD5, 0, 0, 0, 0x08, 0x08]
    }
    /// Next sheet (`E0`).
    pub fn next_sheet() -> [u8; 6] {
        [0xE0, 0, 0, 0, 0, 0]
    }
    /// End job (`D6`).
    pub fn end_job() -> [u8; 6] {
        [0xD6, 0, 0, 0, 0, 0]
    }
    /// REQUEST SENSE, 18 bytes (needs a reservation: without one it closes the connection,
    /// PROTOCOL.md 7.3).
    pub fn request_sense() -> [u8; 6] {
        [0x03, 0, 0, 0, 18, 0]
    }
    /// Image READ: `28 00 00 00 00 WW 30 00 00 00 PP SS` (PROTOCOL.md 8.3).
    pub fn read(back: bool, page: u8, seq: u8) -> [u8; 12] {
        let l = super::READ_LEN.to_be_bytes();
        [
            0x28,
            0,
            0,
            0,
            0,
            super::window(back),
            l[1],
            l[2],
            l[3],
            0,
            page,
            seq,
        ]
    }
    /// Pixel size READ (data type 0x80, 32 bytes): `28 00 80 00 00 WW 00 00 20 00 PP 00`
    /// (PROTOCOL.md 8.4).
    pub fn pixel_size(back: bool, page: u8) -> [u8; 12] {
        [
            0x28,
            0,
            0x80,
            0,
            0,
            super::window(back),
            0,
            0,
            0x20,
            0,
            page,
            0,
        ]
    }
}

/// Width of the scan window in 1/1200 inch (0x2880 = 219.5 mm; PROTOCOL.md 8.2).
pub const WINDOW_WIDTH: u32 = 0x2880;
/// The automatic window length in 1/1200 inch (0xA543 = 895.5 mm): the scanner finds the end of
/// the paper and pads the JPEG to this length (PROTOCOL.md 8.2, 8.4).
pub const AUTO_LENGTH: u32 = 0xA543;

impl PaperPath {
    /// The `E9` pre-read length: 0x4350 for the top chute, 0x4410 for the front slot
    /// (PROTOCOL.md 8.2, "Front slot (return path) job", `[HW]`).
    fn pre_read(self) -> u32 {
        match self {
            PaperPath::FrontSlot => 0x4410,
            PaperPath::TopChute | PaperPath::Empty => 0x4350,
        }
    }
}

/// The 32-byte `E9` block: BE16 X and Y resolution, BE32 window width, BE32 pre-read length,
/// `05 00`, zeros (PROTOCOL.md 8.2; ix1300-wifi `protocol.py` `e9_data`).
pub fn pre_read_block(dpi: u16, path: PaperPath) -> [u8; 32] {
    let mut b = [0u8; 32];
    b[0..2].copy_from_slice(&dpi.to_be_bytes());
    b[2..4].copy_from_slice(&dpi.to_be_bytes());
    b[4..8].copy_from_slice(&WINDOW_WIDTH.to_be_bytes());
    b[8..12].copy_from_slice(&path.pre_read().to_be_bytes());
    b[12] = 0x05;
    b
}

/// The `D4` parameter byte for double feed detection on (PROTOCOL.md 8.2, `[NV]`: `88` in all
/// tests, `00` off).
pub const DOUBLE_FEED_ON: u8 = 0x88;

/// The 0x50-byte `D4` block: 32 bytes of parameters, then the 48-byte window descriptor
/// (PROTOCOL.md 8.2; ix1300-wifi `protocol.py` `d4_data`).
///
/// - Parameters `00 03 01 01 88 00 C1 80 80 80 80 80 80 00`, 17 zeros, `30`: byte 6 `C1` is the
///   automatic colour mode (the only one tested; grey is made on the PC, as for the iX1600),
///   byte 4 the double feed detection (`88` on, `00` off, `[NV]`). Front slot: byte 1 `06`,
///   byte 4 `00` (the vendor software sends `00` there).
/// - Descriptor: +1 `10` (JPEG), +2 and +4 the resolution, +6 `05` (colour), +7 `82` at 300 dpi
///   else `81`, +8 `0D` at 300 dpi, `0A` at 600, else `05`, +10 the window width, +14 the
///   automatic length, +18 `04`, +30 `01`. Only 300 dpi was tested (`[HW]`); 150, 200 and 600
///   dpi are `[NV]`.
pub fn params_block(dpi: u16, path: PaperPath, double_feed: bool) -> [u8; 80] {
    let mut b = [0u8; 80];
    b[..14].copy_from_slice(&[
        0x00, 0x03, 0x01, 0x01, 0x88, 0x00, 0xC1, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x00,
    ]);
    b[31] = 0x30;
    if path == PaperPath::FrontSlot {
        b[1] = 0x06;
        b[4] = 0x00;
    }
    if !double_feed {
        b[4] = 0x00;
    }
    let d = &mut b[32..];
    d[1] = 0x10;
    d[2..4].copy_from_slice(&dpi.to_be_bytes());
    d[4..6].copy_from_slice(&dpi.to_be_bytes());
    d[6] = 0x05;
    d[7] = if dpi == 300 { 0x82 } else { 0x81 };
    d[8] = match dpi {
        300 => 0x0D,
        600 => 0x0A,
        _ => 0x05,
    };
    d[10..14].copy_from_slice(&WINDOW_WIDTH.to_be_bytes());
    d[14..18].copy_from_slice(&AUTO_LENGTH.to_be_bytes());
    d[18] = 0x04;
    d[30] = 0x01;
    b
}

/// The size of a scanned side from the pixel size READ (PROTOCOL.md 8.4; vens-core `image.rs`
/// `PixelSize`): 32 bytes, or 34 with the 2-byte page prefix first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PixelSize {
    /// Width in pixels (+0).
    pub width: u32,
    /// Height of the JPEG, padded to the window length (+4).
    pub padded_height: u32,
    /// The real length of the paper in lines (+12): written into the JPEG's frame header.
    pub real_height: u32,
}

/// Reads a pixel size reply; `None` for another length.
pub fn parse_pixel_size(data: &[u8]) -> Option<PixelSize> {
    let body = match data.len() {
        32 => data,
        34 => &data[2..],
        _ => return None,
    };
    let be = |o: usize| u32::from_be_bytes([body[o], body[o + 1], body[o + 2], body[o + 3]]);
    Some(PixelSize {
        width: be(0),
        padded_height: be(4),
        real_height: be(12),
    })
}

/// A pixel size reply (for the test scanner): width, padded height, paper width, real height,
/// resolution twice, then the second width and length (PROTOCOL.md 8.4 table).
pub fn pixel_size_reply(width: u32, padded: u32, real: u32, dpi: u16) -> Vec<u8> {
    let mut d = Vec::with_capacity(32);
    for v in [width, padded, width, real] {
        d.extend_from_slice(&v.to_be_bytes());
    }
    d.extend_from_slice(&dpi.to_be_bytes());
    d.extend_from_slice(&dpi.to_be_bytes());
    d.extend_from_slice(&width.to_be_bytes());
    d.extend_from_slice(&real.to_be_bytes());
    d.resize(32, 0);
    d
}

/// Sense 3/80/13, "temporary no data": the first READ of a side often answers so; wait 0.1 s and
/// send the same READ again (PROTOCOL.md 8.3, 8.7).
pub fn no_data_yet(s: &Sense) -> bool {
    s.key == 3 && s.asc == 0x80 && s.ascq == 0x13
}

/// Sense 3/80/02, cover open (PROTOCOL.md 8.7, `[NV]`).
pub fn cover_open(s: &Sense) -> bool {
    s.key == 3 && s.asc == 0x80 && s.ascq == 0x02
}

/// The end of a side: sense key 0 with the end-of-medium bit (PROTOCOL.md 8.3).
pub fn end_of_side(s: &Sense) -> bool {
    s.key == 0 && s.eom
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::probe::{Dialect, ReplyFormat, parse_discovery_reply};

    const IP: Ipv4Addr = Ipv4Addr::new(192, 0, 2, 7);
    const MAC: [u8; 6] = [0x02, 0, 0, 0, 0, 0x01];
    // PROTOCOL.md "Conventions": the example host ID
    const ID: [u8; 8] = [0x01, 0x23, 0x45, 0x67, 0x89, 0xAB, 0xCD, 0xEF];

    #[test]
    fn search_and_keepalive_differ_only_at_4() {
        let s = probe(false, IP, MAC);
        let k = probe(true, IP, MAC);
        assert_eq!(&s[0..4], b"VENS");
        assert_eq!(s[4..8], [0, 0, 0, 0]);
        assert_eq!(k[4..8], [0, 0, 0, 1]);
        assert_eq!(s[8..12], [192, 0, 2, 7]);
        assert_eq!(s[12..18], MAC);
        assert_eq!(s[18..24], [0; 6], "0 at 20, as scansnap-vens sends it");
        assert_eq!(s[24..26], [0x00, 0x10]);
        assert_eq!(s[26..], [0; 6]);
        assert_eq!(s[8..], k[8..]);
    }

    #[test]
    fn the_keepalive_answer_is_recognised() {
        assert!(is_keepalive_reply(&keepalive_reply()));
        let mut r = keepalive_reply().to_vec();
        r.push(0);
        assert!(!is_keepalive_reply(&r), "a search reply is longer");
        assert!(!is_keepalive_reply(&[0u8; 12]));
    }

    #[test]
    fn the_reservation_has_every_field_at_its_offset() {
        let b = reserve(&Reserve {
            host_mac: MAC,
            host_ip: IP,
            trigger_port: TRIGGER_PORT,
            host_id: ID,
            local_time: (2026, 12, 20, 18, 5, 9),
            utc_offset_s: 3600,
        });
        assert_eq!(b[0..4], 128u32.to_be_bytes());
        assert_eq!(&b[4..8], b"VENS");
        assert_eq!(b[8..12], [0, 0, 0, 0x11]);
        assert_eq!(b[16..22], MAC);
        assert_eq!(b[32..34], [0x00, 0x10]);
        assert_eq!(b[34], 30);
        assert_eq!(b[36..44], [0; 8], "mode 0, no password");
        assert_eq!(b[44..48], [192, 0, 2, 7]);
        assert_eq!(b[48..52], 55265u32.to_be_bytes());
        assert_eq!(b[100..107], [0x07, 0xEA, 12, 20, 18, 5, 9]);
        assert_eq!(b[108..116], ID);
        assert_eq!(b[116..120], 3600i32.to_be_bytes());
        let set: Vec<usize> = (0..128)
            .filter(|&i| b[i] != 0)
            .filter(|i| {
                ![0..12, 16..22, 32..35, 44..52, 100..120]
                    .iter()
                    .any(|r| r.contains(i))
            })
            .collect();
        assert!(set.is_empty(), "other bytes are 0: {set:?}");
    }

    #[test]
    fn release_and_results() {
        let r = release(MAC);
        assert_eq!(
            r[0..12],
            [0, 0, 0, 32, b'V', b'E', b'N', b'S', 0, 0, 0, 0x12]
        );
        assert_eq!(r[16..22], MAC);
        assert_eq!(r[24..28], [0; 4], "no force");
        assert_eq!(reply_result(&result_reply(20, 0), 20), Some(0));
        assert_eq!(reply_result(&result_reply(20, -6), 20), Some(-6));
        assert_eq!(reply_result(&result_reply(16, 0), 20), None, "length");
        assert_eq!(Refusal::of(0), None);
        assert_eq!(Refusal::of(-4), Some(Refusal::Occupied));
        assert_eq!(Refusal::of(-6), Some(Refusal::NotRegistered));
        assert_eq!(Refusal::of(-42), Some(Refusal::Other(-42)));
        assert_eq!(Refusal::NotRegistered.text(), "host ID not registered (-6)");
    }

    #[test]
    fn the_greeting() {
        let g = greeting();
        assert_eq!(g[..8], [0, 0, 0, 0x10, b'V', b'E', b'N', b'S']);
        assert!(greeting_ok(&g));
        let mut bad = g;
        bad[11] = 1;
        assert!(!greeting_ok(&bad), "status not 0");
    }

    #[test]
    fn the_scsi_frame_is_the_64_byte_layout() {
        let f = scsi_frame(&cdb::pre_read(), 0, &[7; 32], MAC, IP);
        assert_eq!(f.len(), 96);
        assert_eq!(f[0..4], 96u32.to_be_bytes());
        assert_eq!(&f[4..8], b"VENS");
        assert_eq!(f[8..12], [0, 0, 0, 1]);
        assert_eq!(f[16..22], MAC);
        assert_eq!(f[24..28], [192, 0, 2, 7]);
        assert_eq!(f[32..36], 10u32.to_be_bytes());
        assert_eq!(f[36..40], [0; 4]);
        assert_eq!(f[40..44], 32u32.to_be_bytes());
        assert_eq!(f[48..58], [0xE9, 0, 0, 0, 0, 0, 0, 0x20, 0, 0]);
        assert_eq!(f[58..64], [0; 6]);
        assert_eq!(f[64..], [7; 32]);
        for r in [12..16, 22..24, 28..32, 44..48] {
            assert!(f[r].iter().all(|&b| b == 0));
        }
    }

    #[test]
    fn reply_headers() {
        let f = reply_frame(CHECK_CONDITION, &[1, 2, 3]);
        let h = parse_reply_header(&f).unwrap();
        assert_eq!((h.total, h.frame_status, h.scsi_status), (43, 0, 2));
        assert_eq!(parse_reply_header(&f[..39]), None);
        let mut bad = f.clone();
        bad[4] = b'X';
        assert_eq!(parse_reply_header(&bad), None);
    }

    #[test]
    fn paper_path_rules_of_section_2_1() {
        let at = |b2: u8, b3: u8| {
            let mut d = vec![0u8; 0x30];
            d[2] = b2;
            d[3] = b3;
            HwStatus(d).paper()
        };
        assert_eq!(at(0x00, 0x00), PaperPath::TopChute);
        assert_eq!(at(0x80, 0x81), PaperPath::FrontSlot, "measured front slot");
        assert_eq!(at(0x00, 0x80), PaperPath::Empty, "after the front slot job");
        assert_eq!(
            at(0x00, 0x81),
            PaperPath::Empty,
            "exit bit alone is no paper"
        );
        assert_eq!(
            HwStatus(vec![0; 2]).paper(),
            PaperPath::TopChute,
            "E0 decides"
        );
        for p in [PaperPath::TopChute, PaperPath::FrontSlot, PaperPath::Empty] {
            assert_eq!(HwStatus(status_reply(p, None)).paper(), p);
        }
    }

    #[test]
    fn the_registered_host_id() {
        assert_eq!(
            HwStatus(status_reply(PaperPath::Empty, Some(ID))).host_id(),
            Some(ID)
        );
        assert_eq!(
            HwStatus(status_reply(PaperPath::Empty, None)).host_id(),
            None
        );
        assert_eq!(HwStatus(vec![0; 0x20]).host_id(), None, "short reply");
    }

    #[test]
    fn the_app_sees_neither_button_bits_nor_the_host_id() {
        let mut d = status_reply(PaperPath::TopChute, Some(ID));
        d[4] = 0x21;
        d[14] = 0x20;
        let s = HwStatus(d).for_app();
        assert!(!s.button_requested());
        assert!(s.paper_loaded());
        assert_eq!(s.0[0x20..0x28], [0; 8]);
        assert!(
            !HwStatus(status_reply(PaperPath::Empty, None))
                .for_app()
                .paper_loaded()
        );
    }

    #[test]
    fn trigger_datagrams() {
        let t = parse_trigger(&trigger(code::SCAN, 7, false)).unwrap();
        assert_eq!((t.code, t.seq, t.long_press), (1, 7, false));
        assert!(
            parse_trigger(&trigger(code::SCAN, 8, true))
                .unwrap()
                .long_press
        );
        assert_eq!(parse_trigger(&trigger(code::SCAN, 0, false)), None, "seq 0");
        assert_eq!(parse_trigger(&trigger(code::SCAN, 1, false)[..47]), None);
        let p = parse_trigger(&trigger(code::POWER_OFF, 3, false)).unwrap();
        assert_eq!(p.code, code::POWER_OFF);
    }

    #[test]
    fn repeats_count_once_also_when_late() {
        let mut r = Repeats::default();
        let e = |code, seq| TriggerEvent {
            code,
            long_press: false,
            seq,
        };
        assert!(r.first(&e(1, 5)));
        assert!(!r.first(&e(1, 5)));
        assert!(r.first(&e(0x10, 5)), "per code");
        for s in 6..=20 {
            assert!(r.first(&e(1, s)));
        }
        assert!(
            !r.first(&e(1, 5)),
            "16 kept: a late copy still counts as a repeat"
        );
        assert!(r.first(&e(1, 21)));
        assert!(r.first(&e(1, 5)), "after 16 newer ones it is new again");
    }

    #[test]
    fn page_ids_and_reads() {
        assert_eq!((page_id(0, false), page_id(0, true)), (0, 1));
        assert_eq!((page_id(1, false), page_id(1, true)), (2, 3));
        assert_eq!(page_id(128, false), 0, "modulo 256");
        assert_eq!(
            cdb::read(true, 3, 2),
            [0x28, 0, 0, 0, 0, 0x80, 0x30, 0, 0, 0, 3, 2]
        );
        assert_eq!(
            cdb::pixel_size(false, 2),
            [0x28, 0, 0x80, 0, 0, 0, 0, 0, 0x20, 0, 2, 0]
        );
        assert_eq!(cdb::start_job(), [0xD5, 0, 0, 0, 8, 8]);
    }

    #[test]
    fn blocks_of_the_tested_300_dpi_top_chute_job() {
        let e9 = pre_read_block(300, PaperPath::TopChute);
        assert_eq!(
            e9[..14],
            [
                0x01, 0x2C, 0x01, 0x2C, 0, 0, 0x28, 0x80, 0, 0, 0x43, 0x50, 0x05, 0x00
            ]
        );
        assert!(e9[14..].iter().all(|&b| b == 0));
        let d4 = params_block(300, PaperPath::TopChute, true);
        assert_eq!(
            d4[..14],
            [
                0x00, 0x03, 0x01, 0x01, 0x88, 0x00, 0xC1, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x00
            ]
        );
        assert!(d4[14..31].iter().all(|&b| b == 0));
        assert_eq!(d4[31], 0x30);
        let w = &d4[32..];
        assert_eq!(
            w[..10],
            [0, 0x10, 0x01, 0x2C, 0x01, 0x2C, 0x05, 0x82, 0x0D, 0]
        );
        assert_eq!(w[10..18], [0, 0, 0x28, 0x80, 0, 0, 0xA5, 0x43]);
        assert_eq!((w[18], w[30]), (0x04, 0x01));
    }

    #[test]
    fn paper_in_the_front_slot_counts_as_paper_for_the_app() {
        // issue #3: with "start when paper is put in", a sheet in the front slot was not seen
        let front = HwStatus(status_reply(PaperPath::FrontSlot, None));
        assert!(front.for_app().paper_loaded(), "front slot");
        let top = HwStatus(status_reply(PaperPath::TopChute, None));
        assert!(top.for_app().paper_loaded(), "top chute");
        let empty = HwStatus(status_reply(PaperPath::Empty, None));
        assert!(!empty.for_app().paper_loaded(), "empty");
        // the scan itself still tells the two paths apart
        assert_eq!(front.paper(), PaperPath::FrontSlot);
    }

    #[test]
    fn the_front_slot_changes_three_values() {
        // PROTOCOL.md 8.2, "Front slot (return path) job"
        let top = params_block(300, PaperPath::TopChute, true);
        let front = params_block(300, PaperPath::FrontSlot, true);
        let diff: Vec<usize> = (0..80).filter(|&i| top[i] != front[i]).collect();
        assert_eq!(diff, [1, 4]);
        assert_eq!((front[1], front[4]), (0x06, 0x00));
        let e9 = pre_read_block(300, PaperPath::FrontSlot);
        assert_eq!(e9[8..12], [0, 0, 0x44, 0x10]);
    }

    #[test]
    fn resolution_and_double_feed_bytes() {
        let off = params_block(300, PaperPath::TopChute, false);
        assert_eq!(off[4], 0);
        let d600 = params_block(600, PaperPath::TopChute, true);
        assert_eq!(d600[32 + 7..32 + 9], [0x81, 0x0A]);
        assert_eq!(d600[32 + 2..32 + 6], [0x02, 0x58, 0x02, 0x58]);
        let d150 = params_block(150, PaperPath::TopChute, true);
        assert_eq!(d150[32 + 7..32 + 9], [0x81, 0x05]);
        assert_eq!(
            pre_read_block(200, PaperPath::TopChute)[0..4],
            [0, 200, 0, 200]
        );
    }

    #[test]
    fn pixel_size_with_and_without_prefix() {
        let r = pixel_size_reply(2592, 10576, 9856, 300);
        assert_eq!(r.len(), 32);
        let p = parse_pixel_size(&r).unwrap();
        assert_eq!(
            (p.width, p.padded_height, p.real_height),
            (2592, 10576, 9856)
        );
        let mut pre = vec![4, 0];
        pre.extend_from_slice(&r);
        assert_eq!(parse_pixel_size(&pre), Some(p));
        assert_eq!(parse_pixel_size(&r[..20]), None);
    }

    #[test]
    fn the_made_up_reply_parses_as_the_newer_vens_layout() {
        let r = discovery_reply(IP, 53218, 53219, MAC, "TEST00000013");
        let d = parse_discovery_reply(&r).unwrap();
        assert_eq!(d.dialect(), Some(Dialect::Vens));
        assert_eq!(d.format, ReplyFormat::Vens144);
        assert_eq!(d.model.as_deref(), Some("ScanSnap iX1300"));
        assert_eq!(d.password, Some(false));
        assert_eq!((d.scan_port, d.control_port), (Some(53218), Some(53219)));
        let info = reply_info(&r).unwrap();
        assert_eq!((info.password, info.device_status), (false, 0));
        let mut invalid = r.clone();
        invalid[6..8].copy_from_slice(&[0xFF, 0xFF]);
        assert_eq!(reply_info(&invalid), None);
    }

    #[test]
    fn sense_helpers() {
        let s = |key, asc, ascq, eom| Sense {
            key,
            asc,
            ascq,
            eom,
            info: 0,
        };
        assert!(no_data_yet(&s(3, 0x80, 0x13, false)));
        assert!(cover_open(&s(3, 0x80, 0x02, false)));
        assert!(end_of_side(&s(0, 0, 0, true)));
        assert!(!end_of_side(&s(3, 0x80, 0x03, true)));
    }
}
