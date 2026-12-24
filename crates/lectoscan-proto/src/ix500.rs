//! The older `VENS` dialect of the ScanSnap iX500, iX100 and iX110: frames, the discovery reply,
//! the registration with the scanner's Wi-Fi password, the UDP notices and the scan blocks,
//! without any I/O (`lectoscan-net` sends them).
//!
//! Sources, each fact below names its place:
//! - scansnack (MIT, <https://github.com/elte0/scansnack>): `docs/protocol-ix500.md` and
//!   `src/scansnap/adapters/ix500/` at commit `cf3464f`, the iX100 write-up
//!   `docs/protocol-ix100.md` and `src/scansnap/adapters/ix100/` of pull request #31 (commit
//!   `63fb953`, not merged). The scan blocks and the registration body are adapted from its
//!   `scanner.py` and `control.py` (credited in `THIRD_PARTY_NOTICES.md`).
//! - AirScap (MIT, <https://github.com/mzyy94/AirScap>, `protocol.en.md`): the same `VENS`
//!   frames as the mobile ScanSnap Connect Application sends them to an iX500, among them a
//!   registration without a host ID ([`ReserveMode::Connect`]).
//! - open-scansnap (MIT, <https://github.com/thomergil/open-scansnap>, `AGENTS.md`, "Wi-Fi scan
//!   protocol"): keep-alive, the release `0x12`, the host ID ScanSnap Home computes on a Mac.
//! - hgjazhgj/ScanSnap-ix110-driver (no licence, facts only): the iX100 accepts a host ID made
//!   up by the client.
//!
//! "derived" marks a conclusion of ours from comparing these. Lectoscan has not been tried on a
//! real iX500, iX100 or iX110 yet.

use std::net::Ipv4Addr;

use crate::model::{IX100, IX110, IX500, Model};

/// Magic bytes at offset 4 of every frame and datagram of the dialect.
pub const MAGIC: [u8; 4] = *b"VENS";
/// Length of the client header (scansnack `protocol-ix500.md`, "TCP framing").
pub const CLIENT_HEADER: usize = 32;
/// Length of the server header and the greeting.
pub const SERVER_HEADER: usize = 16;
/// Largest frame accepted (64 MiB, as for `ssNR`).
pub const MAX_FRAME: u32 = 1 << 26;
/// Port the Scan button and power-off notices go to: the registered host's notification port
/// (scansnack `protocol-ix500.md`, "Notifications"; ScanSnap Home's value).
pub const NOTICE_PORT: u16 = 55265;
/// Port of the power-on notice, broadcast and to the registered host (scansnack
/// `protocol-ix500.md`, "Notifications": "Port number for startup notice").
pub const STARTUP_PORT: u16 = 53220;
/// Length of the `C2` hardware status (scansnack `protocol-ix500.md`, "Scan sequence";
/// `scsi.py` `C2_LEN`).
pub const STATUS_LEN: u8 = 0x20;
/// Allocation length of each image `READ`, as ScanSnap Home sends it (scansnack `scanner.py`
/// `READ_LEN`, both models).
pub const READ_LEN: u32 = 0x30_0000;
/// Length of the registration body ScanSnap Home sends (scansnack `control.py`
/// `REGISTER_BODY_LEN`).
pub const REGISTER_LEN: usize = 96;
/// Length of the registration body the ScanSnap Connect Application sends (AirScap
/// `protocol.en.md` section 4.3: a 384-byte frame).
pub const CONNECT_REGISTER_LEN: usize = 352;
/// Key of the password encoding (scansnack `control.py` `PASSWORD_KEY`; AirScap section 4.5.1).
pub const PASSWORD_KEY: &[u8; 16] = b"pFusCANsNapFiPfu";

/// Control command: registration ("reserve").
pub const CMD_REGISTER: u32 = 0x11;
/// Control command: release (open-scansnap `AGENTS.md`: `SsSvcPCWIFITelReleaseScanner`).
pub const CMD_RELEASE: u32 = 0x12;
/// Control command: device name (64 bytes).
pub const CMD_NAME: u32 = 0x13;
/// Control command: Wi-Fi status.
pub const CMD_STATE: u32 = 0x30;

/// Registration accepted.
pub const REG_OK: i32 = 0;
/// The scanner wants its Wi-Fi password (scansnack `protocol-ix500.md`, "Registration", live).
pub const REG_NO_PASSWORD: i32 = -2;
/// Wrong Wi-Fi password (live; AirScap section 4.3 "invalid identity").
pub const REG_WRONG_PASSWORD: i32 = -3;
/// In use by another computer, over Wi-Fi or USB (live).
pub const REG_IN_USE: i32 = -4;
/// The host ID is not in the scanner's host table (live; open-scansnap "wrong HostID").
pub const REG_UNKNOWN_HOST: i32 = -7;
/// The same from an iX500 (firmware 0U00) after a factory reset (issue #6).
pub const REG_NO_HOST: i32 = -6;

/// Notice: the Scan button (scansnack `notify.py` `BUTTON`).
pub const EVENT_BUTTON: u32 = 0x01;
/// Notice: the lid was closed, the scanner turns off (`notify.py` `POWER_OFF`).
pub const EVENT_POWER_OFF: u32 = 0x10;
/// Notice: the lid was opened, the scanner is on (`notify.py` `POWER_ON`).
pub const EVENT_POWER_ON: u32 = 0x21;
/// Length of a notice.
pub const NOTICE_LEN: usize = 48;

/// Which of the two layouts of this dialect a model uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Variant {
    /// iX500: duplex sheet feeder, blocks derived from ScanSnap Home's iX500 code.
    Ix500,
    /// iX100 and iX110: one sheet at a time, simplex, blocks only as captured.
    Ix100,
}

/// The variant of `model`; `None` for models of other dialects.
pub fn variant(model: &Model) -> Option<Variant> {
    if *model == IX500 {
        Some(Variant::Ix500)
    } else if *model == IX100 || *model == IX110 {
        Some(Variant::Ix100)
    } else {
        None
    }
}

// ---------- frames ----------

/// Builds a client frame: `u32 length | VENS | u32 command | u32 0 | 6 B host MAC | u16 0 |
/// 4 B extra | u32 0`, then `body` (scansnack `wire.py` `client_frame`). On the scan channel the
/// command is 1 and `extra` is 0 (`protocol-ix500.md`, "TCP framing": the field that carries
/// the host IP on the iX1500 is 0 on the iX500).
pub fn client_frame(command: u32, body: &[u8], host_mac: [u8; 6], extra: [u8; 4]) -> Vec<u8> {
    let total = u32::try_from(CLIENT_HEADER + body.len()).expect("frame body too large");
    let mut f = Vec::with_capacity(CLIENT_HEADER + body.len());
    f.extend_from_slice(&total.to_be_bytes());
    f.extend_from_slice(&MAGIC);
    f.extend_from_slice(&command.to_be_bytes());
    f.extend_from_slice(&[0; 4]);
    f.extend_from_slice(&host_mac);
    f.extend_from_slice(&[0; 2]);
    f.extend_from_slice(&extra);
    f.extend_from_slice(&[0; 4]);
    f.extend_from_slice(body);
    f
}

/// Builds a server frame: `u32 length | VENS | u32 0 | u32 status`, then `body` (for the test
/// scanner; scansnack `wire.py` `server_frame`).
pub fn server_frame(status: u32, body: &[u8]) -> Vec<u8> {
    let mut f = Vec::with_capacity(SERVER_HEADER + body.len());
    f.extend_from_slice(&((SERVER_HEADER + body.len()) as u32).to_be_bytes());
    f.extend_from_slice(&MAGIC);
    f.extend_from_slice(&[0; 4]);
    f.extend_from_slice(&status.to_be_bytes());
    f.extend_from_slice(body);
    f
}

/// A frame that cannot be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum FrameError {
    /// Bytes 4..8 are not `VENS`.
    #[error("not a VENS frame (bad magic)")]
    BadMagic,
    /// Length field below the header or above 64 MiB.
    #[error("invalid frame length {0}")]
    BadLength(u32),
}

/// Reassembles `VENS` frames from a byte stream (split or joined arbitrarily).
#[derive(Debug, Default)]
pub struct FrameReader {
    buf: Vec<u8>,
}

impl FrameReader {
    /// Appends received bytes.
    pub fn push(&mut self, data: &[u8]) {
        self.buf.extend_from_slice(data);
    }

    /// The next complete frame, or `None` if more bytes are needed.
    pub fn next_frame(&mut self) -> Result<Option<Vec<u8>>, FrameError> {
        if self.buf.len() < 8 {
            return Ok(None);
        }
        if self.buf[4..8] != MAGIC {
            return Err(FrameError::BadMagic);
        }
        let length = u32::from_be_bytes([self.buf[0], self.buf[1], self.buf[2], self.buf[3]]);
        if (length as usize) < SERVER_HEADER || length > MAX_FRAME {
            return Err(FrameError::BadLength(length));
        }
        let length = length as usize;
        if self.buf.len() < length {
            return Ok(None);
        }
        Ok(Some(self.buf.drain(..length).collect()))
    }
}

// ---------- discovery ----------

/// What the 132-byte discovery reply of an iX500 or iX100 tells beyond the fields every reply
/// has (scansnack `protocol-ix500.md`, "Discovery and heartbeat"; `protocol-ix100.md`,
/// "Discovery"; AirScap section 3.3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Announce {
    /// Device name at 40, e.g. `iX500-A0XX012345` (model and serial number).
    pub name: String,
    /// Interface version at 8 (6 on firmware 0U00 and 0V00, 4 on 0M00).
    pub interface_version: u16,
    /// State at 36: 4 while a host is registered, 1 after power on, 2 over USB (scansnack marks
    /// the meanings UNVERIFIED).
    pub state: u32,
    /// The registered host's address at 120; `None` for `0.0.0.0`.
    pub registered_ip: Option<Ipv4Addr>,
    /// The registered host's ID at 124; `None` when all zero.
    pub registered_host_id: Option<[u8; 8]>,
}

impl Announce {
    /// The serial number at the end of the device name (see [`serial_of_name`]).
    pub fn serial(&self) -> Option<String> {
        serial_of_name(&self.name)
    }
}

/// Reads the fields of a 132-byte `VENS` reply; `None` for shorter replies or another tag.
pub fn parse_announce(b: &[u8]) -> Option<Announce> {
    if b.len() < 132 || b[0..4] != MAGIC {
        return None;
    }
    let name_raw = &b[40..104];
    let end = name_raw
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(name_raw.len());
    // any device can answer a probe: keep printable ASCII only, as `probe::text_at` does
    let name: String = name_raw[..end]
        .iter()
        .map(|&c| {
            if c.is_ascii_graphic() || c == b' ' {
                char::from(c)
            } else {
                '?'
            }
        })
        .collect::<String>()
        .trim()
        .to_owned();
    let ip = Ipv4Addr::new(b[120], b[121], b[122], b[123]);
    let host_id: [u8; 8] = b[124..132].try_into().ok()?;
    Some(Announce {
        name,
        interface_version: u16::from_be_bytes([b[8], b[9]]),
        state: u32::from_be_bytes([b[36], b[37], b[38], b[39]]),
        registered_ip: (!ip.is_unspecified()).then_some(ip),
        registered_host_id: (host_id != [0; 8]).then_some(host_id),
    })
}

/// The serial number in a device name `<model>-<serial>`: the part after the last hyphen, when
/// it is at least four letters or digits long and ends in four digits (scansnack `device.py`
/// `serial_in_name`; open-scansnap `discovery.py` `NAME`). `None` for a renamed scanner whose
/// name has no serial (scansnack open question 8).
pub fn serial_of_name(name: &str) -> Option<String> {
    let (model, serial) = name.rsplit_once('-')?;
    let ok = !model.is_empty()
        && serial.len() >= 4
        && serial.bytes().all(|c| c.is_ascii_alphanumeric())
        && serial.bytes().rev().take(4).all(|c| c.is_ascii_digit());
    ok.then(|| serial.to_owned())
}

/// The factory Wi-Fi password: the last four digits of the serial number (scansnack
/// `control.py` `default_password`; the ScanSnap Manager manual, see
/// `docs/scanners-scansnap-wifi.md`).
pub fn default_password(serial: &str) -> Option<String> {
    let tail = serial.get(serial.len().checked_sub(4)?..)?;
    tail.bytes()
        .all(|c| c.is_ascii_digit())
        .then(|| tail.to_owned())
}

/// Builds a 132-byte reply (for the test scanner; the layout of [`parse_announce`]).
#[allow(clippy::too_many_arguments)]
pub fn announce_reply(
    model: &Model,
    name: &str,
    interface_version: u16,
    scanner_ip: Ipv4Addr,
    ports: (u16, u16),
    mac: [u8; 6],
    state: u32,
    registered: Option<(Ipv4Addr, [u8; 8])>,
) -> Vec<u8> {
    let mut r = vec![0u8; 132];
    r[0..4].copy_from_slice(&MAGIC);
    r[8..10].copy_from_slice(&interface_version.to_be_bytes());
    r[10..12].copy_from_slice(&0x30u16.to_be_bytes());
    r[12..16].copy_from_slice(&[0xff; 4]);
    r[16..20].copy_from_slice(&scanner_ip.octets());
    r[20..24].copy_from_slice(&u32::from(ports.0).to_be_bytes());
    r[24..28].copy_from_slice(&u32::from(ports.1).to_be_bytes());
    r[28..34].copy_from_slice(&mac);
    r[36..40].copy_from_slice(&state.to_be_bytes());
    let n = name.len().min(64);
    r[40..40 + n].copy_from_slice(&name.as_bytes()[..n]);
    // the product field is padded with spaces, as the iX500 sends it (`ScanSnap iX500  `)
    let mut product = [b' '; 16];
    let p = model.name.len().min(16);
    product[..p].copy_from_slice(&model.name.as_bytes()[..p]);
    r[104..120].copy_from_slice(&product);
    if let Some((ip, id)) = registered {
        r[120..124].copy_from_slice(&ip.octets());
        r[124..132].copy_from_slice(&id);
    }
    r
}

/// The keep-alive probe: the 32-byte `VENS` probe with seq 1, flag `0x1000` and the port it is
/// sent from (scansnack `protocol-ix500.md`, "Discovery and heartbeat"; `discovery.py`
/// `build_probe`). Without it the scanner drops the registration after about 40 s
/// (open-scansnap `AGENTS.md`, "Keep-alive").
pub fn heartbeat_probe(host_ip: Ipv4Addr, host_mac: [u8; 6], port: u16) -> [u8; 32] {
    let mut b = crate::probe::probe_for(crate::probe::Dialect::Vens, host_ip, host_mac, 1);
    b[22..24].copy_from_slice(&port.to_be_bytes());
    b[24..26].copy_from_slice(&0x1000u16.to_be_bytes());
    b
}

// ---------- password ----------

/// A password the scanner cannot take.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum PasswordError {
    /// Empty, longer than 16 characters or not printable ASCII.
    #[error("the scanner's password has 1 to 16 printable ASCII characters")]
    Invalid,
}

/// Encodes the Wi-Fi password as ScanSnap Home does: for the character `c` at position `i`
/// the three decimal digits of `ord(KEY[i]) + ord(c) + 11` (scansnack `control.py`
/// `encode_password`; AirScap section 4.5.1). At most 16 characters, printable ASCII.
pub fn encode_password(password: &str) -> Result<String, PasswordError> {
    let ok = (1..=PASSWORD_KEY.len()).contains(&password.len())
        && password.bytes().all(|c| c.is_ascii_graphic());
    if !ok {
        return Err(PasswordError::Invalid);
    }
    Ok(password
        .bytes()
        .zip(PASSWORD_KEY)
        .map(|(c, k)| format!("{:03}", u32::from(*k) + u32::from(c) + 11))
        .collect())
}

/// Decodes an encoded password field (for the test scanner); `None` if it is not one.
pub fn decode_password(field: &[u8]) -> Option<String> {
    let end = field.iter().position(|&c| c == 0).unwrap_or(field.len());
    let digits = std::str::from_utf8(&field[..end]).ok()?;
    if digits.is_empty() || digits.len() % 3 != 0 || digits.len() / 3 > PASSWORD_KEY.len() {
        return None;
    }
    (0..digits.len() / 3)
        .map(|i| {
            let v: u32 = digits.get(3 * i..3 * i + 3)?.parse().ok()?;
            let c = v.checked_sub(u32::from(PASSWORD_KEY[i]) + 11)?;
            u8::try_from(c).ok().map(char::from)
        })
        .collect()
}

// ---------- registration ----------

/// Who the registration says is asking.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReserveMode {
    /// ScanSnap Home on a computer: reserve mode 0, the host ID from the scanner's host table
    /// (scansnack `control.py` `register_body`).
    Pc,
    /// The mobile ScanSnap Connect Application: reserve mode 1, no host ID, interface version 4
    /// with timeout 5, 352-byte body (AirScap `protocol.en.md` section 4.3 and
    /// `internal/vens/packets.go` `MarshalReserveRequest`). Tried when the scanner does not know
    /// any host ID we have (derived: the Connect Application reached the iX500 over Wi-Fi
    /// without a USB set-up).
    Connect,
}

/// The fields of a registration (control `0x11`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Registration {
    /// Who asks.
    pub mode: ReserveMode,
    /// The interface version from the discovery reply.
    pub interface_version: u16,
    /// This computer's address.
    pub host_ip: Ipv4Addr,
    /// The port the notices go to.
    pub host_port: u16,
    /// The Wi-Fi password in plain text; `None` when the scanner has none.
    pub password: Option<String>,
    /// The host ID (ignored in [`ReserveMode::Connect`]).
    pub host_id: [u8; 8],
    /// Local time: year, month, day, hour, minute, second.
    pub local_time: (u16, u8, u8, u8, u8, u8),
    /// Minus the UTC offset in seconds.
    pub tz_bias_s: i32,
}

/// The registration body. [`ReserveMode::Pc`], 96 bytes (scansnack `protocol-ix500.md`,
/// "Registration", body offsets): interface version (u16), `0x1e`, 0; reserve mode 0; password
/// flag; host IP; notification port (u32); encoded password (48 bytes); local time; host ID;
/// time zone bias (only for interface version > 3). The iX100's capture has the same layout
/// (scansnack `protocol-ix100.md`, "Reservation": derived, its "token" `175134176179` is the
/// encoded factory password `4505` and its tail `fffff1f0` the bias of UTC+1).
/// [`ReserveMode::Connect`], 352 bytes: `00 04 05 00`, reserve mode 1, password flag, host IP,
/// port, password, time, no host ID, bias.
pub fn registration_body(r: &Registration) -> Result<Vec<u8>, PasswordError> {
    let (len, version, timeout, mode) = match r.mode {
        ReserveMode::Pc => (REGISTER_LEN, r.interface_version, 0x1e, 0u32),
        ReserveMode::Connect => (CONNECT_REGISTER_LEN, 4, 0x05, 1),
    };
    let mut b = vec![0u8; len];
    b[0..2].copy_from_slice(&version.to_be_bytes());
    b[2] = timeout;
    b[4..8].copy_from_slice(&mode.to_be_bytes());
    if let Some(pw) = &r.password {
        let code = encode_password(pw)?;
        b[8..12].copy_from_slice(&1u32.to_be_bytes());
        b[20..20 + code.len()].copy_from_slice(code.as_bytes());
    }
    b[12..16].copy_from_slice(&r.host_ip.octets());
    b[16..20].copy_from_slice(&u32::from(r.host_port).to_be_bytes());
    let (y, mo, d, h, mi, s) = r.local_time;
    b[68..70].copy_from_slice(&y.to_be_bytes());
    b[70..76].copy_from_slice(&[mo, d, h, mi, s, 0]);
    if r.mode == ReserveMode::Pc {
        b[76..84].copy_from_slice(&r.host_id);
    }
    if r.mode == ReserveMode::Connect || r.interface_version > 3 {
        b[84..88].copy_from_slice(&r.tz_bias_s.to_be_bytes());
    }
    Ok(b)
}

/// A registration as the test scanner reads it from a frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Registered {
    /// Who asked.
    pub mode: ReserveMode,
    /// The interface version sent.
    pub interface_version: u16,
    /// The password, decoded; `None` without the password flag.
    pub password: Option<String>,
    /// The host's address and notification port.
    pub host: (Ipv4Addr, u16),
    /// The host ID.
    pub host_id: [u8; 8],
}

/// Reads a registration frame (header included); `None` if it is too short.
pub fn parse_registration(frame: &[u8]) -> Option<Registered> {
    let b = frame.get(CLIENT_HEADER..CLIENT_HEADER + REGISTER_LEN)?;
    let word = |o: usize| u32::from_be_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]);
    let password = (word(8) == 1)
        .then(|| decode_password(&b[20..68]))
        .flatten();
    Some(Registered {
        mode: if word(4) == 1 {
            ReserveMode::Connect
        } else {
            ReserveMode::Pc
        },
        interface_version: u16::from_be_bytes([b[0], b[1]]),
        password,
        host: (
            Ipv4Addr::new(b[12], b[13], b[14], b[15]),
            u16::try_from(word(16)).unwrap_or(0),
        ),
        host_id: b[76..84].try_into().ok()?,
    })
}

/// The status of a registration reply: the i32 at 8 (scansnack `control.py` `register`; the
/// 20-byte reply `u32 length | VENS | i32 status | u32 | u32 0`). `None` for a short reply.
pub fn registration_status(reply: &[u8]) -> Option<i32> {
    if reply.len() < 12 || reply[4..8] != MAGIC {
        return None;
    }
    Some(i32::from_be_bytes([
        reply[8], reply[9], reply[10], reply[11],
    ]))
}

/// The registration reply (for the test scanner): 20 bytes, status at 8, `0x00040000` at 12 as
/// firmware 0M00 sends it in every reply.
pub fn registration_reply(status: i32) -> Vec<u8> {
    let mut f = vec![0u8; 20];
    f[0..4].copy_from_slice(&20u32.to_be_bytes());
    f[4..8].copy_from_slice(&MAGIC);
    f[8..12].copy_from_slice(&status.to_be_bytes());
    f[12..16].copy_from_slice(&0x0004_0000u32.to_be_bytes());
    f
}

/// The 4-byte extra field of the release `0x12`: 1, as the iX100 capture has it (scansnack
/// `control.py` `release_body`; the same field the iX1600's `0x12` carries; AirScap section 4.2
/// names it "enforce").
pub const RELEASE_EXTRA: [u8; 4] = [0, 0, 0, 1];

/// The device name of a `0x13` reply (64 bytes after the 16-byte header), trimmed; `None` when
/// empty.
pub fn device_name(reply: &[u8]) -> Option<String> {
    let raw = reply.get(SERVER_HEADER..)?;
    let raw = &raw[..raw.len().min(64)];
    let end = raw.iter().position(|&c| c == 0).unwrap_or(raw.len());
    let name: String = raw[..end]
        .iter()
        .filter(|c| c.is_ascii_graphic())
        .map(|&c| char::from(c))
        .collect();
    (!name.is_empty()).then_some(name)
}

// ---------- notices ----------

/// A UDP notice from the scanner: `u32 0x30 | VENS | u32 event | u32 0 | u8 counter at 16`,
/// scanner IP at 20 where the model fills it in (scansnack `scansnap_wifi/notify.py`;
/// `protocol-ix500.md`, "Notifications").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Notice {
    /// [`EVENT_BUTTON`], [`EVENT_POWER_OFF`], [`EVENT_POWER_ON`] or another code.
    pub event: u32,
    /// Counter at 16: one more per event, the three copies carry the same value; it starts at 1
    /// again after power on.
    pub counter: u8,
}

/// Parses a notice; `None` for anything else.
pub fn parse_notice(b: &[u8]) -> Option<Notice> {
    if b.len() < NOTICE_LEN || b[4..8] != MAGIC || b[0..4] != (NOTICE_LEN as u32).to_be_bytes() {
        return None;
    }
    Some(Notice {
        event: u32::from_be_bytes([b[8], b[9], b[10], b[11]]),
        counter: b[16],
    })
}

/// Builds a notice (for the test scanner).
pub fn notice(event: u32, counter: u8, scanner_ip: Ipv4Addr, mac: [u8; 6]) -> [u8; NOTICE_LEN] {
    let mut b = [0u8; NOTICE_LEN];
    b[0..4].copy_from_slice(&(NOTICE_LEN as u32).to_be_bytes());
    b[4..8].copy_from_slice(&MAGIC);
    b[8..12].copy_from_slice(&event.to_be_bytes());
    b[16] = counter;
    b[20..24].copy_from_slice(&scanner_ip.octets());
    b[24..30].copy_from_slice(&mac);
    b
}

// ---------- scan ----------

/// Width and height of the automatic page size in 1/1200 inch, the size ScanSnap Home sends by
/// default (scansnack `scanner.py` `PAGE_SIZES["auto"]`). Fixed sizes are not used: Lectoscan
/// crops on the PC.
pub const IX500_AUTO: (u32, u32) = (0x28D0, 0x44DC);

/// The iX100's `E9` block for 300 dpi and automatic size, as captured (scansnack
/// `ix100/scanner.py` `E9_BLOCK_300_AUTO`: "only the captured case is verified").
pub const IX100_E9_300_AUTO: [u8; 13] = [
    0x01, 0x2c, 0x01, 0x2c, 0x00, 0x00, 0x28, 0x80, 0x00, 0x00, 0xa5, 0x43, 0x05,
];

/// The iX100's `D4` block for 300 dpi and automatic size, as captured (scansnack
/// `ix100/scanner.py` `D4_BLOCK_300_AUTO`), zero-padded to 80 bytes.
pub const IX100_D4_300_AUTO: [u8; 51] = [
    0x00, 0x01, 0x01, 0x01, 0x00, 0x00, 0xc1, 0x80, 0x80, 0xd0, 0x80, 0x80, 0x80, 0x00, 0x00, 0x01,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x30,
    0x00, 0x10, 0x01, 0x2c, 0x01, 0x2c, 0x05, 0x81, 0x0d, 0x00, 0x00, 0x00, 0x28, 0x80, 0x00, 0x00,
    0xa5, 0x43, 0x04,
];

/// The `E9` window block (32 bytes). iX500: `u16 dpi | u16 dpi | u32 width | u32 height | 05`
/// with the automatic size (scansnack `scanner.py` `window_block`). iX100: the captured block;
/// it was only seen for 300 dpi, the only resolution its [`Model`] lists.
pub fn window_block(v: Variant, dpi: u16) -> [u8; 32] {
    let mut b = [0u8; 32];
    match v {
        Variant::Ix500 => {
            let d = dpi.to_be_bytes();
            b[0..4].copy_from_slice(&[d[0], d[1], d[0], d[1]]);
            b[4..8].copy_from_slice(&IX500_AUTO.0.to_be_bytes());
            b[8..12].copy_from_slice(&IX500_AUTO.1.to_be_bytes());
            b[12] = 0x05;
        }
        Variant::Ix100 => b[..IX100_E9_300_AUTO.len()].copy_from_slice(&IX100_E9_300_AUTO),
    }
    b
}

/// The `D4` mode block (80 bytes: 32 bytes of parameters, then the window descriptor).
///
/// iX500 (scansnack `scanner.py` `mode_block`, after ScanSnap Home's iX500 code; colour, 300 dpi
/// and automatic size byte-identical to its captures): byte 1 `03`, 2 and 3 `01` (automatic
/// size), 4 the double feed detection (`d0` ultrasonic, `00` off), 6 `c1`, 7..9 `80`, 10 `90` at
/// 300 dpi else `80`, 11 and 12 `80`, 13 `80` at 600 dpi, 31 `30`; descriptor `00 10`, dpi,
/// dpi, `05`, `81`, the JPEG quality (`05` at 150/200, `00` at 300, `0a` at 600), width, height,
/// `04`. The iX500 always sends colour (`protocol-ix500.md`, "Scan parameters").
/// iX100: the captured block; its double feed byte stays as captured.
pub fn mode_block(v: Variant, dpi: u16, double_feed: bool) -> [u8; 80] {
    let mut b = [0u8; 80];
    match v {
        Variant::Ix500 => {
            b[1] = 3;
            b[2] = 1;
            b[3] = 1;
            b[4] = if double_feed { 0xD0 } else { 0x00 };
            b[6] = 0xC1;
            b[7..10].copy_from_slice(&[0x80; 3]);
            b[10] = if dpi == 300 { 0x90 } else { 0x80 };
            b[11..13].copy_from_slice(&[0x80; 2]);
            b[13] = if dpi == 600 { 0x80 } else { 0x00 };
            b[31] = 0x30;
            let d = dpi.to_be_bytes();
            b[32..34].copy_from_slice(&[0x00, 0x10]);
            b[34..38].copy_from_slice(&[d[0], d[1], d[0], d[1]]);
            b[38] = 5;
            b[39] = 0x81;
            b[40] = match dpi {
                150 | 200 => 5,
                600 => 0x0A,
                _ => 0,
            };
            b[42..46].copy_from_slice(&IX500_AUTO.0.to_be_bytes());
            b[46..50].copy_from_slice(&IX500_AUTO.1.to_be_bytes());
            b[50] = 4;
        }
        Variant::Ix100 => b[..IX100_D4_300_AUTO.len()].copy_from_slice(&IX100_D4_300_AUTO),
    }
    b
}

/// Command descriptor blocks of the dialect that differ from `ssNR`'s.
pub mod cdb {
    use super::{READ_LEN, STATUS_LEN};

    /// `C2` hardware status, 0x20 bytes.
    pub fn status() -> Vec<u8> {
        vec![0xC2, 0, 0, 0, 0, 0, 0, 0, STATUS_LEN, 0]
    }
    /// `D5` open session as ScanSnap Home sends it to these models: `d5 00 00 00 08 08`
    /// (scansnack `scanner.py`, both models).
    pub fn open_session() -> Vec<u8> {
        vec![0xD5, 0, 0, 0, 0x08, 0x08]
    }
    /// `READ` of one side: byte 5 `80` for the back, byte 10 the image index (iX500: 0, 2, 4 ...
    /// for the fronts, one more for the backs; iX100: always 0), 0x300000 bytes (scansnack
    /// `scanner.py` `_read_cdb`; `ix100/scanner.py` `_read_cdb`).
    pub fn read(back: bool, index: u8) -> Vec<u8> {
        let l = READ_LEN.to_be_bytes();
        vec![
            0x28,
            0,
            0,
            0x02,
            0,
            if back { 0x80 } else { 0 },
            l[1],
            l[2],
            l[3],
            0,
            index,
            0,
        ]
    }
    /// `READ` of the image info, 32 bytes. iX500: `28 00 80 00 00 80 00 00 20 00 <index> 00` with
    /// the back's index (`scanner.py` `_info_cdb`); iX100: `28 00 80 00 00 00 00 00 20 00 00 00`
    /// (`ix100/scanner.py` `_info_cdb`).
    pub fn image_info(ix100: bool, index: u8) -> Vec<u8> {
        if ix100 {
            vec![0x28, 0, 0x80, 0, 0, 0, 0, 0, 0x20, 0, 0, 0]
        } else {
            vec![0x28, 0, 0x80, 0, 0, 0x80, 0, 0, 0x20, 0, index, 0]
        }
    }
    /// The page counters (`D9`, 32 bytes): documented for the iX500 on firmware 0U00 and 0M00
    /// (scansnack `protocol-ix500.md`, "Device info").
    pub fn counters() -> Vec<u8> {
        vec![0xD9, 0, 0, 0, 0x20, 0]
    }
}

/// Width and height in pixels from an image info block. iX500: `u32 width | u32 max height |
/// u32 width | u32 height | u16 dpi | u16 dpi` (scansnack `scanner.py` `parse_image_info`).
/// iX100: width at 0, height at 12, dpi at 18 and 20 (`ix100/scanner.py`
/// `parse_image_info`). `None` when the block is too short or a size is 0 or implausible.
pub fn image_size(v: Variant, d: &[u8]) -> Option<(u32, u32)> {
    let need = match v {
        Variant::Ix500 => 20,
        Variant::Ix100 => 22,
    };
    if d.len() < need {
        return None;
    }
    let be = |o: usize| u32::from_be_bytes([d[o], d[o + 1], d[o + 2], d[o + 3]]);
    let (w, h) = (be(0), be(12));
    (w > 0 && h > 0 && w < 20_000 && h < 100_000).then_some((w, h))
}

/// The image info block (for the test scanner), in the layout of `v`.
pub fn image_info_block(v: Variant, width: u32, height: u32, dpi: u16) -> [u8; 32] {
    let mut d = [0u8; 32];
    d[0..4].copy_from_slice(&width.to_be_bytes());
    d[4..8].copy_from_slice(&IX500_AUTO.1.to_be_bytes());
    d[8..12].copy_from_slice(&width.to_be_bytes());
    d[12..16].copy_from_slice(&height.to_be_bytes());
    let o = match v {
        Variant::Ix500 => 16,
        Variant::Ix100 => 18,
    };
    d[o..o + 2].copy_from_slice(&dpi.to_be_bytes());
    d[o + 2..o + 4].copy_from_slice(&dpi.to_be_bytes());
    d
}

/// The JPEG inside an iX100 READ payload: from the first `FF D8 FF` to the last `FF D9`
/// (scansnack `ix100/scanner.py` `_extract_jpeg`: "a short header, then the JPEG"). `None`
/// without both markers.
pub fn extract_jpeg(data: &[u8]) -> Option<&[u8]> {
    let start = data.windows(3).position(|w| w == [0xff, 0xd8, 0xff])?;
    let end = data.windows(2).rposition(|w| w == [0xff, 0xd9])?;
    (end > start).then(|| &data[start..end + 2])
}

#[cfg(test)]
mod tests {
    use super::*;

    const IP: Ipv4Addr = Ipv4Addr::new(192, 0, 2, 7);

    fn registration(mode: ReserveMode, version: u16, pw: Option<&str>) -> Registration {
        Registration {
            mode,
            interface_version: version,
            host_ip: IP,
            host_port: NOTICE_PORT,
            password: pw.map(str::to_owned),
            host_id: [0x0a, 0x0b, 0x0c, 0x0d, 0x0e, 0x0f, 0, 0],
            local_time: (2026, 12, 20, 21, 5, 9),
            tz_bias_s: -3600,
        }
    }

    #[test]
    fn the_password_is_encoded_as_documented() {
        // AirScap protocol.en.md section 4.5.1: "0700" -> "171136176174"
        assert_eq!(encode_password("0700").unwrap(), "171136176174");
        // scansnack protocol-ix100.md: the captured "token" is the encoded factory password of a
        // serial ending in 4505 (derived)
        assert_eq!(encode_password("4505").unwrap(), "175134176179");
        assert_eq!(
            decode_password(b"175134176179\0\0").as_deref(),
            Some("4505")
        );
        assert_eq!(
            decode_password(encode_password("Ab-9xyz").unwrap().as_bytes()).as_deref(),
            Some("Ab-9xyz")
        );
        for bad in ["", "x y", "\u{e4}bc", "12345678901234567"] {
            assert_eq!(encode_password(bad), Err(PasswordError::Invalid), "{bad}");
        }
        assert_eq!(encode_password("1234567890123456").unwrap().len(), 48);
        assert_eq!(decode_password(b"12"), None);
    }

    #[test]
    fn the_factory_password_comes_from_the_serial_in_the_name() {
        assert_eq!(
            serial_of_name("iX500-TEST000005").as_deref(),
            Some("TEST000005")
        );
        assert_eq!(default_password("TEST000005").as_deref(), Some("0005"));
        assert_eq!(
            serial_of_name("iX100-AB1CD12345").as_deref(),
            Some("AB1CD12345")
        );
        // a renamed scanner: no serial, so no factory password
        for name in ["Office", "iX500-", "-1234", "My-Scanner", "iX500-12x4"] {
            assert_eq!(serial_of_name(name), None, "{name}");
        }
        assert_eq!(default_password("123"), None);
        assert_eq!(default_password("ABCD"), None);
    }

    #[test]
    fn the_registration_body_has_scansnacks_offsets() {
        let b = registration_body(&registration(ReserveMode::Pc, 6, Some("0005"))).unwrap();
        assert_eq!(b.len(), 96);
        assert_eq!(&b[0..4], &[0, 6, 0x1e, 0]);
        assert_eq!(&b[4..12], &[0, 0, 0, 0, 0, 0, 0, 1]);
        assert_eq!(&b[12..16], &IP.octets());
        assert_eq!(&b[16..20], &55265u32.to_be_bytes());
        assert_eq!(&b[20..32], encode_password("0005").unwrap().as_bytes());
        assert!(b[32..68].iter().all(|&x| x == 0));
        assert_eq!(&b[68..76], &[0x07, 0xea, 12, 20, 21, 5, 9, 0]);
        assert_eq!(&b[76..84], &[0x0a, 0x0b, 0x0c, 0x0d, 0x0e, 0x0f, 0, 0]);
        assert_eq!(&b[84..88], &[0xff, 0xff, 0xf1, 0xf0], "bias of UTC+1");
        assert!(b[88..].iter().all(|&x| x == 0));
        // the frame is 0x80 bytes, as in scansnack's capture
        assert_eq!(
            client_frame(CMD_REGISTER, &b, [2, 0, 0, 0, 0, 1], [0; 4]).len(),
            0x80
        );
    }

    #[test]
    fn the_ix100_capture_is_this_layout() {
        // scansnack ix100/control.py reserve_body, payload from frame offset 36: u32 0, u32 1,
        // host IP, port, token, date at 64, host ID at 72, tail at 80; the same bytes as ours
        let b = registration_body(&registration(ReserveMode::Pc, 6, Some("4505"))).unwrap();
        let frame = client_frame(CMD_REGISTER, &b, [2, 0, 0, 0, 0, 1], [0; 4]);
        assert_eq!(
            &frame[32..36],
            &[0x00, 0x06, 0x1e, 0x00],
            "HCA_OPTION_RESERVE"
        );
        let p = &frame[36..];
        assert_eq!(&p[0..8], &[0, 0, 0, 0, 0, 0, 0, 1]);
        assert_eq!(&p[16..28], b"175134176179");
        assert_eq!(&p[80..84], &[0xff, 0xff, 0xf1, 0xf0], "HCA_TAIL");
    }

    #[test]
    fn old_interface_versions_send_no_bias_and_no_password_sends_no_flag() {
        let b = registration_body(&registration(ReserveMode::Pc, 3, None)).unwrap();
        assert_eq!(&b[0..2], &[0, 3]);
        assert_eq!(&b[8..12], &[0; 4]);
        assert!(b[20..68].iter().all(|&x| x == 0));
        assert_eq!(&b[84..88], &[0; 4]);
        assert!(registration_body(&registration(ReserveMode::Pc, 6, Some(""))).is_err());
    }

    #[test]
    fn the_connect_application_registration() {
        // AirScap protocol.en.md section 4.3: frame of 384 bytes, 00040500, 1, 1, IP, port,
        // identity, time, no host ID, bias
        let b = registration_body(&registration(ReserveMode::Connect, 6, Some("0700"))).unwrap();
        assert_eq!(b.len(), 352);
        let f = client_frame(CMD_REGISTER, &b, [2, 0, 0, 0, 0, 1], [0; 4]);
        assert_eq!(f.len(), 384);
        assert_eq!(&f[32..44], &[0, 4, 5, 0, 0, 0, 0, 1, 0, 0, 0, 1]);
        assert_eq!(&f[52..64], b"171136176174");
        assert_eq!(&f[108..116], &[0; 8], "no host ID");
        assert_eq!(&f[116..120], &(-3600i32).to_be_bytes());
        let r = parse_registration(&f).unwrap();
        assert_eq!(r.mode, ReserveMode::Connect);
        assert_eq!(r.password.as_deref(), Some("0700"));
    }

    #[test]
    fn registrations_are_read_back_by_the_test_scanner() {
        let b = registration_body(&registration(ReserveMode::Pc, 6, Some("0005"))).unwrap();
        let f = client_frame(CMD_REGISTER, &b, [2, 0, 0, 0, 0, 1], [0; 4]);
        let r = parse_registration(&f).unwrap();
        assert_eq!(r.mode, ReserveMode::Pc);
        assert_eq!(r.interface_version, 6);
        assert_eq!(r.password.as_deref(), Some("0005"));
        assert_eq!(r.host, (IP, NOTICE_PORT));
        assert_eq!(r.host_id, [0x0a, 0x0b, 0x0c, 0x0d, 0x0e, 0x0f, 0, 0]);
        assert_eq!(parse_registration(&f[..100]), None);
    }

    #[test]
    fn registration_replies() {
        for s in [
            REG_OK,
            REG_NO_PASSWORD,
            REG_WRONG_PASSWORD,
            REG_IN_USE,
            REG_UNKNOWN_HOST,
            REG_NO_HOST,
        ] {
            assert_eq!(registration_status(&registration_reply(s)), Some(s));
        }
        assert_eq!(registration_status(&[0; 8]), None);
        let mut ssnr = registration_reply(0);
        ssnr[4..8].copy_from_slice(b"ssNR");
        assert_eq!(registration_status(&ssnr), None);
    }

    #[test]
    fn frames_round_trip() {
        let f = client_frame(1, b"abc", [1, 2, 3, 4, 5, 6], [0; 4]);
        assert_eq!(&f[..12], &[0, 0, 0, 35, b'V', b'E', b'N', b'S', 0, 0, 0, 1]);
        assert_eq!(&f[16..22], &[1, 2, 3, 4, 5, 6]);
        assert_eq!(&f[24..28], &[0; 4], "no host IP in the extra field");
        let mut r = FrameReader::default();
        let a = server_frame(0, &[]);
        let b = server_frame(2, &[7; 30]);
        let mut joined = a.clone();
        joined.extend_from_slice(&b[..9]);
        r.push(&joined);
        assert_eq!(r.next_frame().unwrap(), Some(a));
        assert_eq!(r.next_frame().unwrap(), None);
        r.push(&b[9..]);
        assert_eq!(r.next_frame().unwrap(), Some(b));
        let mut bad = FrameReader::default();
        bad.push(&crate::frame::client_frame(1, &[], [0; 6], [0; 4]));
        assert_eq!(bad.next_frame(), Err(FrameError::BadMagic));
        let mut short = FrameReader::default();
        short.push(&[0, 0, 0, 15, b'V', b'E', b'N', b'S']);
        assert_eq!(short.next_frame(), Err(FrameError::BadLength(15)));
    }

    #[test]
    fn the_132_byte_reply() {
        let id = [0x12, 0x34, 0x56, 0x78, 0x9a, 0xbc, 0, 0];
        let r = announce_reply(
            &IX500,
            "iX500-TEST000005",
            6,
            Ipv4Addr::new(192, 0, 2, 52),
            (53218, 53219),
            [2, 0, 0, 0, 0, 5],
            4,
            Some((Ipv4Addr::new(192, 0, 2, 9), id)),
        );
        assert_eq!(r.len(), 132);
        assert_eq!(&r[104..120], b"ScanSnap iX500  ");
        let a = parse_announce(&r).unwrap();
        assert_eq!(a.name, "iX500-TEST000005");
        assert_eq!(a.serial().as_deref(), Some("TEST000005"));
        assert_eq!((a.interface_version, a.state), (6, 4));
        assert_eq!(a.registered_ip, Some(Ipv4Addr::new(192, 0, 2, 9)));
        assert_eq!(a.registered_host_id, Some(id));
        let d = crate::probe::parse_discovery_reply(&r).unwrap();
        assert_eq!(d.format, crate::probe::ReplyFormat::Vens132);
        assert_eq!(d.model.as_deref(), Some("ScanSnap iX500"));
        let free = announce_reply(
            &IX100,
            "iX100-TEST000010",
            6,
            Ipv4Addr::new(192, 0, 2, 53),
            (53218, 53219),
            [2, 0, 0, 0, 0, 0x10],
            1,
            None,
        );
        let a = parse_announce(&free).unwrap();
        assert_eq!((a.registered_ip, a.registered_host_id), (None, None));
        assert_eq!(parse_announce(&free[..131]), None);
        // a name with control characters is made printable
        let mut odd = free.clone();
        odd[40..44].copy_from_slice(b"i\x1bX\n");
        assert_eq!(parse_announce(&odd).unwrap().name, "i?X?0-TEST000010");
    }

    #[test]
    fn the_heartbeat_probe() {
        let p = heartbeat_probe(IP, [1, 2, 3, 4, 5, 6], 55264);
        assert_eq!(&p[0..8], &[b'V', b'E', b'N', b'S', 0, 0, 0, 1]);
        assert_eq!(&p[8..12], &IP.octets());
        assert_eq!(&p[12..18], &[1, 2, 3, 4, 5, 6]);
        assert_eq!(&p[22..26], &[0xd7, 0xe0, 0x10, 0x00]);
    }

    #[test]
    fn notices_round_trip() {
        let n = notice(EVENT_BUTTON, 3, IP, [2, 0, 0, 0, 0, 5]);
        assert_eq!(
            parse_notice(&n),
            Some(Notice {
                event: EVENT_BUTTON,
                counter: 3
            })
        );
        assert_eq!(parse_notice(&n[..47]), None);
        let mut ssnr = n;
        ssnr[4..8].copy_from_slice(b"ssNR");
        assert_eq!(parse_notice(&ssnr), None);
        let on = notice(EVENT_POWER_ON, 1, IP, [0; 6]);
        assert_eq!(parse_notice(&on).unwrap().event, EVENT_POWER_ON);
        // the iX1500's ssNR notice is not read as one
        let other = crate::status::button_notice(1, IP, [0; 6]);
        assert_eq!(parse_notice(&other), None);
    }

    #[test]
    fn the_ix500_blocks_at_300_dpi_match_the_capture() {
        // scansnack protocol-ix500.md "Scan parameters": the colour/300/auto block is
        // byte-identical to the captures
        let w = window_block(Variant::Ix500, 300);
        assert_eq!(
            &w[..13],
            &[
                0x01, 0x2c, 0x01, 0x2c, 0, 0, 0x28, 0xd0, 0, 0, 0x44, 0xdc, 0x05
            ]
        );
        assert!(w[13..].iter().all(|&x| x == 0));
        let m = mode_block(Variant::Ix500, 300, true);
        let head = [
            0x00, 0x03, 0x01, 0x01, 0xd0, 0x00, 0xc1, 0x80, 0x80, 0x80, 0x90, 0x80, 0x80, 0x00,
        ];
        assert_eq!(&m[..14], &head);
        assert_eq!(m[31], 0x30);
        assert_eq!(
            &m[32..51],
            &[
                0x00, 0x10, 0x01, 0x2c, 0x01, 0x2c, 0x05, 0x81, 0x00, 0x00, 0x00, 0x00, 0x28, 0xd0,
                0x00, 0x00, 0x44, 0xdc, 0x04
            ]
        );
        assert!(m[51..].iter().all(|&x| x == 0));
        // other resolutions and the double feed switch
        let m600 = mode_block(Variant::Ix500, 600, false);
        assert_eq!(
            (m600[4], m600[10], m600[13], m600[40]),
            (0, 0x80, 0x80, 0x0a)
        );
        assert_eq!(&m600[34..38], &[0x02, 0x58, 0x02, 0x58]);
        let m150 = mode_block(Variant::Ix500, 150, true);
        assert_eq!((m150[10], m150[13], m150[40]), (0x80, 0, 5));
        assert_eq!(&window_block(Variant::Ix500, 200)[..4], &[0, 0xc8, 0, 0xc8]);
    }

    #[test]
    fn the_ix100_blocks_are_the_captured_ones() {
        // scansnack ix100/scanner.py E9_BLOCK_300_AUTO and D4_BLOCK_300_AUTO
        let hex = |b: &[u8]| b.iter().map(|x| format!("{x:02x}")).collect::<String>();
        assert_eq!(
            hex(&window_block(Variant::Ix100, 300)),
            "012c012c000028800000a5430500000000000000000000000000000000000000"
        );
        assert_eq!(
            hex(&mode_block(Variant::Ix100, 300, true)),
            format!(
                "{}{}",
                "000101010000c18080d0808080000001000000000000000000000000000000300010012c012c05810d00000028800000a54304",
                "00".repeat(29)
            )
        );
    }

    #[test]
    fn read_and_info_cdbs() {
        assert_eq!(
            cdb::read(false, 0),
            [0x28, 0, 0, 2, 0, 0, 0x30, 0, 0, 0, 0, 0]
        );
        assert_eq!(
            cdb::read(true, 3),
            [0x28, 0, 0, 2, 0, 0x80, 0x30, 0, 0, 0, 3, 0]
        );
        assert_eq!(
            cdb::image_info(false, 1),
            [0x28, 0, 0x80, 0, 0, 0x80, 0, 0, 0x20, 0, 1, 0]
        );
        assert_eq!(
            cdb::image_info(true, 0),
            [0x28, 0, 0x80, 0, 0, 0, 0, 0, 0x20, 0, 0, 0]
        );
        assert_eq!(cdb::open_session(), [0xd5, 0, 0, 0, 8, 8]);
        assert_eq!(cdb::status(), [0xc2, 0, 0, 0, 0, 0, 0, 0, 0x20, 0]);
    }

    #[test]
    fn image_info_layouts() {
        // scansnack protocol-ix100.md "Image info": the captured payload
        let ix100: Vec<u8> = [
            0x00, 0x00, 0x0a, 0x20, 0x00, 0x00, 0x29, 0x50, 0x00, 0x00, 0x0a, 0x20, 0x00, 0x00,
            0x0e, 0x48, 0x00, 0x00, 0x01, 0x2c, 0x01, 0x2c, 0x00, 0x00, 0x0a, 0x20, 0x00, 0x00,
            0x0e, 0x4c, 0x00, 0x00,
        ]
        .to_vec();
        assert_eq!(image_size(Variant::Ix100, &ix100), Some((2592, 3656)));
        let b = image_info_block(Variant::Ix500, 2480, 3508, 300);
        assert_eq!(image_size(Variant::Ix500, &b), Some((2480, 3508)));
        assert_eq!(&b[16..20], &[0x01, 0x2c, 0x01, 0x2c]);
        let c = image_info_block(Variant::Ix100, 2592, 3656, 300);
        assert_eq!(&c[18..22], &[0x01, 0x2c, 0x01, 0x2c]);
        assert_eq!(image_size(Variant::Ix500, &[0; 10]), None);
        assert_eq!(image_size(Variant::Ix500, &[0; 32]), None);
    }

    #[test]
    fn jpegs_are_found_behind_a_header() {
        let data = [0x00, 0x01, 0xff, 0xd8, 0xff, 0xe0, 1, 2, 0xff, 0xd9, 0, 0];
        assert_eq!(
            extract_jpeg(&data),
            Some(&[0xff, 0xd8, 0xff, 0xe0, 1, 2, 0xff, 0xd9][..])
        );
        assert_eq!(extract_jpeg(&[0xff, 0xd9, 0xff, 0xd8, 0xff]), None);
        assert_eq!(extract_jpeg(&[1, 2, 3]), None);
    }

    #[test]
    fn device_names() {
        let mut r = server_frame(0, &[0; 64]);
        r[16..32].copy_from_slice(b"iX500-TEST000005");
        assert_eq!(device_name(&r).as_deref(), Some("iX500-TEST000005"));
        assert_eq!(device_name(&server_frame(0, &[0; 64])), None);
    }

    #[test]
    fn variants_of_the_models() {
        assert_eq!(variant(&IX500), Some(Variant::Ix500));
        assert_eq!(variant(&IX100), Some(Variant::Ix100));
        assert_eq!(variant(&IX110), Some(Variant::Ix100));
        assert_eq!(variant(&crate::model::IX1600), None);
    }
}
