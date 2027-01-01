//! Sessions with the ScanSnap iX500, iX100 and iX110: the older `VENS` dialect (see
//! [`lectoscan_proto::ix500`] for the bytes and the sources).
//!
//! A session opens the way ScanSnap Home does with an iX500 (scansnack `docs/protocol-ix500.md`
//! and `src/scansnap/adapters/ix500/device.py`, commit `cf3464f`): the `VENS` search for the
//! interface version, the serial number and the host ID the scanner has registered; the
//! registration `0x11` with the encoded Wi-Fi password (the factory one, the last four digits
//! of the serial number, unless the user entered another); the keep-alive; the scan channel
//! with `INQUIRY` and `C2`. The scanner keeps a table of host IDs that only ScanSnap Home's
//! Wi-Fi set-up over USB writes (`-7` otherwise), so the host ID is taken from what the scanner
//! names in its search reply, else the one that worked before, else the MAC with two zero bytes
//! (ScanSnap Home's on a Mac, open-scansnap `discovery.py` `mac_hostid`; scansnack's iX100
//! default). When the scanner knows none of them, the registration of the mobile ScanSnap
//! Connect Application is tried, which carries no host ID (AirScap `protocol.en.md` section 4.3;
//! a guess that it lets a computer in without the USB set-up). Lectoscan has not been tried on a
//! real iX500, iX100 or iX110 yet.

mod wire;

use std::collections::BTreeMap;
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Duration;

use lectoscan_proto::Status;
use lectoscan_proto::ix500::{
    self as vens, Announce, CMD_REGISTER, CMD_RELEASE, EVENT_BUTTON, EVENT_POWER_OFF,
    EVENT_POWER_ON, READ_LEN, REG_IN_USE, REG_NO_HOST, REG_NO_PASSWORD, REG_OK, REG_UNKNOWN_HOST,
    REG_WRONG_PASSWORD, RELEASE_EXTRA, Registration, ReserveMode, STARTUP_PORT, STATUS_LEN,
    Variant, cdb,
};
use lectoscan_proto::model::Model;
use lectoscan_proto::probe::Discovery;
use lectoscan_proto::scsi::{
    COUNTERS_LEN, Counters, Inquiry, Sense, Side, parse_counters, parse_inquiry, parse_sense,
};
use lectoscan_proto::{ScanSettings, image};
use serde::{Deserialize, Serialize};
use tokio::net::UdpSocket;
use tokio::task::JoinHandle;

use crate::session::{
    CMD_T, MAX_PAGE_BYTES, MAX_SHEETS, Page, QUICK_T, first_forgets, registration_time,
};
use crate::{Endpoint, Error, Identity, Stop};
use wire::Channel;

/// Limit for `E0` (feed) and `READ`.
const FEED_T: Duration = Duration::from_secs(20);
/// Limit for the page counter read.
const COUNTERS_T: Duration = Duration::from_secs(2);
/// Keep-alive: a burst of probes this often. The scanner drops a registration about 40 s after
/// it was made unless kept alive (open-scansnap `AGENTS.md`: at least every 10 s); ScanSnap Home
/// sends three probes 0.5 s apart every 30 s (scansnack `protocol-ix500.md`).
const HEARTBEAT_EVERY: Duration = Duration::from_secs(10);
const HEARTBEAT_BURST: u32 = 3;
const HEARTBEAT_GAP: Duration = Duration::from_millis(500);
/// How long the iX100 waits for the next sheet after one was read: it has no reliable signal that
/// a stack is over (scansnack `protocol-ix100.md`). 10 s were too short for a user (issue #16), and
/// the Scan button or "Finish" ends the wait at once.
pub const NEXT_SHEET_WAIT: Duration = Duration::from_secs(30);
/// How often the feeder and the button are looked at while waiting: a short press must not fall
/// between two looks.
const NEXT_SHEET_POLL: Duration = Duration::from_millis(100);
/// Copies of one notice arriving within this window count once (scansnack
/// `scansnap_wifi/notify.py` `REPEAT_WINDOW`: three copies 0.5 s apart; the counter starts at
/// 1 again after power on).
const REPEAT_WINDOW: Duration = Duration::from_secs(3);

/// What a session with an iX500, iX100 or iX110 needs from the caller: the Wi-Fi password the
/// user entered (`None`: the factory password from the serial number), where the host IDs that
/// worked are kept (`ix500.json` in the app folder; none: nothing is kept), and how long an
/// iX100 waits for the next sheet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Access {
    password: Option<String>,
    path: Option<PathBuf>,
    sheet_wait: Duration,
}

impl Default for Access {
    fn default() -> Access {
        Access::none()
    }
}

/// A scanner as this computer knows it, by serial number.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Known {
    /// The host ID the scanner accepted, 16 hex digits; empty for the Connect Application's
    /// registration.
    pub host_id: String,
    /// `pc` (as ScanSnap Home) or `connect` (as the ScanSnap Connect Application).
    pub mode: String,
    /// The interface version of the search reply.
    #[serde(default)]
    pub interface_version: u16,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct File {
    version: u32,
    /// The serial number of the scanner seen last, for a session opened while the scanner does
    /// not answer the search.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last: Option<String>,
    #[serde(default)]
    scanners: BTreeMap<String, Known>,
}

impl Access {
    /// No password entered, nothing kept, the standard wait.
    pub fn none() -> Access {
        Access {
            password: None,
            path: None,
            sheet_wait: NEXT_SHEET_WAIT,
        }
    }

    /// Keeps what worked in `path`.
    pub fn file(path: impl Into<PathBuf>) -> Access {
        Access {
            path: Some(path.into()),
            ..Access::none()
        }
    }

    /// With the password the user entered; `None` or empty: the factory one.
    pub fn with_password(mut self, password: Option<String>) -> Access {
        self.password = password.filter(|p| !p.is_empty());
        self
    }

    /// With another wait for the iX100's next sheet (tests).
    pub fn with_sheet_wait(mut self, wait: Duration) -> Access {
        self.sheet_wait = wait;
        self
    }

    /// Where the file lives, if any.
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    fn read(&self) -> File {
        // an unreadable file is the same as none: it only saves a search for the host ID
        self.path
            .as_ref()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    fn write(&self, file: &File) -> Result<(), Error> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        let failed = |e: std::io::Error| {
            Error::Identity(format!("{} cannot be written: {e}", path.display()))
        };
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir).map_err(failed)?;
        }
        let text = serde_json::to_string_pretty(file)
            .map_err(|e| Error::Identity(format!("{} not written: {e}", path.display())))?;
        let tmp = path.with_extension("json.new");
        std::fs::write(&tmp, format!("{text}\n")).map_err(failed)?;
        std::fs::rename(&tmp, path).map_err(failed)
    }

    /// What is known about the scanner with this serial number.
    pub fn get(&self, serial: &str) -> Option<Known> {
        self.read().scanners.get(serial).cloned()
    }

    /// The serial number of the scanner seen last.
    pub fn last(&self) -> Option<String> {
        self.read().last
    }

    fn put(&self, serial: &str, known: Known) -> Result<(), Error> {
        let mut file = self.read();
        file.version = 1;
        file.last = Some(serial.to_owned());
        file.scanners.insert(serial.to_owned(), known);
        self.write(&file)
    }

    /// Forgets every scanner (a reset scanner, or another computer took its place).
    pub fn forget_all(&self) -> Result<(), Error> {
        if self.path.as_ref().is_some_and(|p| p.exists()) {
            self.write(&File {
                version: 1,
                ..File::default()
            })?;
        }
        Ok(())
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex8(s: &str) -> Option<[u8; 8]> {
    if s.len() != 16 {
        return None;
    }
    let mut out = [0u8; 8];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(s.get(2 * i..2 * i + 2)?, 16).ok()?;
    }
    Some(out)
}

/// The model a scanner that stays silent to the search names in its `VENS` device name (`0x13`,
/// e.g. `iX500-...`; scansnack `control.py` `device_name`), when it is one of the older `VENS`
/// models.
pub(crate) async fn named_model(ep: &Endpoint, mac: [u8; 6]) -> Option<&'static Model> {
    let reply = wire::control(ep, vens::CMD_NAME, &[], mac, [0; 4], CMD_T)
        .await
        .ok()
        .flatten()?;
    Model::by_name(&vens::device_name(&reply)?)
        .filter(|m| m.api == lectoscan_proto::model::Api::VensOld)
}

/// Aborts its tasks when dropped.
#[derive(Debug)]
struct Tasks(Vec<JoinHandle<()>>);

impl Drop for Tasks {
    fn drop(&mut self) {
        for t in &self.0 {
            t.abort();
        }
    }
}

/// The keep-alive: [`vens::heartbeat_probe`] in bursts (see [`HEARTBEAT_EVERY`]).
async fn heartbeat(ep: &Endpoint, host_ip: Ipv4Addr, mac: [u8; 6]) -> Result<Tasks, Error> {
    let sock = UdpSocket::bind((host_ip, 0))
        .await
        .map_err(Error::Unreachable)?;
    let port = sock.local_addr().map_err(Error::Unreachable)?.port();
    let pkt = vens::heartbeat_probe(host_ip, mac, port);
    let to = (ep.ip, ep.discovery_port);
    Ok(Tasks(vec![tokio::spawn(async move {
        loop {
            for i in 0..HEARTBEAT_BURST {
                if i > 0 {
                    tokio::time::sleep(HEARTBEAT_GAP).await;
                }
                let _ = sock.send_to(&pkt, to).await;
            }
            tokio::time::sleep(HEARTBEAT_EVERY).await;
        }
    })]))
}

/// The notices the scanner sends by UDP: the Scan button and power off to the registered
/// notification port, power on to [`STARTUP_PORT`] (scansnack `protocol-ix500.md`,
/// "Notifications"). Stops when dropped.
#[derive(Debug)]
struct Notices {
    /// Presses not taken yet.
    presses: Arc<AtomicU32>,
    /// Set when the scanner was turned off or on: the registration is gone.
    lost: Arc<AtomicBool>,
    /// The notification port announced in the registration.
    port: u16,
    /// Whether the power-on port was free.
    startup: bool,
    _tasks: Tasks,
}

fn listen(
    sock: UdpSocket,
    scanner: Ipv4Addr,
    presses: Arc<AtomicU32>,
    lost: Arc<AtomicBool>,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        let mut buf = [0u8; 512];
        let mut last: Option<(u32, u8, tokio::time::Instant)> = None;
        loop {
            let Ok((n, from)) = sock.recv_from(&mut buf).await else {
                tokio::time::sleep(Duration::from_millis(20)).await;
                continue;
            };
            if from.ip() != std::net::IpAddr::V4(scanner) {
                continue;
            }
            let Some(note) = vens::parse_notice(&buf[..n]) else {
                continue;
            };
            let now = tokio::time::Instant::now();
            if last.is_some_and(|(e, c, t)| {
                e == note.event && c == note.counter && now - t < REPEAT_WINDOW
            }) {
                continue;
            }
            last = Some((note.event, note.counter, now));
            match note.event {
                EVENT_BUTTON => {
                    presses.fetch_add(1, Ordering::SeqCst);
                }
                EVENT_POWER_OFF | EVENT_POWER_ON => lost.store(true, Ordering::SeqCst),
                _ => {}
            }
        }
    })
}

impl Notices {
    /// Listens on `local:port` (port 0: any free one) and on the power-on port; `None` when
    /// `port` is taken (ScanSnap Home holds it while it runs): the Scan button then only shows
    /// in the status.
    async fn start(local: Ipv4Addr, scanner: Ipv4Addr, port: u16) -> Option<Notices> {
        let sock = UdpSocket::bind((local, port)).await.ok()?;
        let port = sock.local_addr().ok()?.port();
        let presses = Arc::new(AtomicU32::new(0));
        let lost = Arc::new(AtomicBool::new(false));
        let mut tasks = vec![listen(sock, scanner, presses.clone(), lost.clone())];
        // the power-on notice also goes to the registered host itself: the address that
        // reaches the scanner is enough
        let startup = UdpSocket::bind((local, STARTUP_PORT)).await.ok();
        let has_startup = startup.is_some();
        if let Some(s) = startup {
            tasks.push(listen(s, scanner, presses.clone(), lost.clone()));
        }
        Some(Notices {
            presses,
            lost,
            port,
            startup: has_startup,
            _tasks: Tasks(tasks),
        })
    }
}

/// The Scan button in the `C2` status. While a job runs the iX100 sends no notice: the bit is set
/// as long as the button is down (scansnack PR #34, `protocol-ix100.md`, seen on a real one).
#[derive(Debug, Default)]
struct Switch {
    /// The last status showed it up: only then a set bit is a new press.
    released: bool,
    /// Pressed since this was last cleared.
    pressed: bool,
}

/// What the registration was made with, for the log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Registered {
    /// The scanner's serial number, if its name tells it.
    pub serial: Option<String>,
    /// As ScanSnap Home or as the Connect Application.
    pub mode: ReserveMode,
    /// Where the host ID came from.
    pub host_id_from: HostIdFrom,
    /// Whether the password was the one the user entered (else the factory one, or none).
    pub password_entered: bool,
}

/// Where the host ID of a registration came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostIdFrom {
    /// The one that worked before (`ix500.json`).
    Kept,
    /// The scanner's search reply (the host it has registered).
    Scanner,
    /// This computer's MAC with two zero bytes.
    Mac,
    /// Lectoscan's own identity.
    Identity,
    /// None: the Connect Application's registration.
    None,
}

impl Registered {
    /// One line for the log, in plain English, without the host ID or the serial number.
    pub fn describe(&self) -> String {
        format!(
            "registered {}{}, password {}",
            match self.mode {
                ReserveMode::Pc => "as ScanSnap Home does",
                ReserveMode::Connect => "as the ScanSnap Connect Application does (no host ID)",
            },
            match self.host_id_from {
                HostIdFrom::Kept => ", with the host ID that worked before",
                HostIdFrom::Scanner => ", with the host ID the scanner names",
                HostIdFrom::Mac => ", with a host ID from this computer's MAC",
                HostIdFrom::Identity => ", with Lectoscan's own host ID",
                HostIdFrom::None => "",
            },
            if self.password_entered {
                "as entered"
            } else {
                "from the serial number"
            }
        )
    }
}

/// What the scanner's search reply and the kept file tell about it.
struct Facts {
    serial: Option<String>,
    interface_version: u16,
    announce: Option<Announce>,
    kept: Option<Known>,
}

fn facts(found: Option<&Discovery>, access: &Access) -> Facts {
    let announce = found.and_then(|d| vens::parse_announce(&d.raw));
    let serial = announce
        .as_ref()
        .and_then(Announce::serial)
        .or_else(|| announce.is_none().then(|| access.last()).flatten());
    let kept = serial.as_deref().and_then(|s| access.get(s));
    let interface_version = announce
        .as_ref()
        .map(|a| a.interface_version)
        .filter(|&v| v != 0)
        .or(kept
            .as_ref()
            .map(|k| k.interface_version)
            .filter(|&v| v != 0))
        // scansnack: 6 on firmware 0U00 (iX500) and 0V00 (iX100)
        .unwrap_or(6);
    Facts {
        serial,
        interface_version,
        announce,
        kept,
    }
}

/// Registers this computer (`0x11`), trying the host IDs in turn while the scanner answers
/// `-7` or `-6`, then the Connect Application's registration.
async fn register(
    ep: &Endpoint,
    id: &Identity,
    host_ip: Ipv4Addr,
    host_port: u16,
    facts: &Facts,
    access: &Access,
) -> Result<Registered, Error> {
    let mac = id.host_mac;
    let entered = access.password.is_some();
    let password = access
        .password
        .clone()
        .or_else(|| facts.serial.as_deref().and_then(vens::default_password));
    let mut candidates: Vec<(ReserveMode, [u8; 8], HostIdFrom)> = Vec::new();
    let mut add = |mode, host_id: [u8; 8], from| {
        if !candidates.iter().any(|c| c.0 == mode && c.1 == host_id) {
            candidates.push((mode, host_id, from));
        }
    };
    if let Some(k) = &facts.kept {
        match (k.mode.as_str(), unhex8(&k.host_id)) {
            ("connect", _) => add(ReserveMode::Connect, [0; 8], HostIdFrom::None),
            (_, Some(h)) => add(ReserveMode::Pc, h, HostIdFrom::Kept),
            _ => {}
        }
    }
    if let Some(h) = facts.announce.as_ref().and_then(|a| a.registered_host_id) {
        add(ReserveMode::Pc, h, HostIdFrom::Scanner);
    }
    let mut from_mac = [0u8; 8];
    from_mac[..6].copy_from_slice(&mac);
    add(ReserveMode::Pc, from_mac, HostIdFrom::Mac);
    add(ReserveMode::Pc, id.host_id, HostIdFrom::Identity);
    add(ReserveMode::Connect, [0; 8], HostIdFrom::None);

    for (mode, host_id, from) in candidates {
        let (local_time, tz_bias_s) = registration_time();
        let body = vens::registration_body(&Registration {
            mode,
            interface_version: facts.interface_version,
            host_ip,
            host_port,
            password: password.clone(),
            host_id,
            local_time,
            tz_bias_s,
        })
        .map_err(|_| Error::Password { entered })?;
        let reply = wire::control(ep, CMD_REGISTER, &body, mac, [0; 4], CMD_T).await?;
        let status = reply.as_deref().and_then(vens::registration_status);
        match status {
            Some(REG_OK) => {
                if let Some(serial) = &facts.serial {
                    // only saves a search next time: a file that cannot be written changes
                    // nothing about this session
                    let _ = access.put(
                        serial,
                        Known {
                            host_id: if mode == ReserveMode::Pc {
                                hex(&host_id)
                            } else {
                                String::new()
                            },
                            mode: if mode == ReserveMode::Pc {
                                "pc".into()
                            } else {
                                "connect".into()
                            },
                            interface_version: facts.interface_version,
                        },
                    );
                }
                return Ok(Registered {
                    serial: facts.serial.clone(),
                    mode,
                    host_id_from: from,
                    password_entered: entered,
                });
            }
            Some(REG_UNKNOWN_HOST | REG_NO_HOST) => continue,
            Some(REG_NO_PASSWORD | REG_WRONG_PASSWORD) => return Err(Error::Password { entered }),
            Some(REG_IN_USE) | None => return Err(Error::Busy),
            Some(other) => {
                return Err(Error::Rejected(format!(
                    "the registration was refused with status {other}"
                )));
            }
        }
    }
    Err(Error::HostNotRegistered)
}

/// A registered connection to an iX500, iX100 or iX110.
///
/// Dropping it without [`close`](Ix500::close) sends neither `D6` nor the release: the
/// scanner keeps the registration until the keep-alive stops for about 40 s.
#[derive(Debug)]
pub(crate) struct Ix500 {
    ep: Endpoint,
    mac: [u8; 6],
    model: &'static Model,
    variant: Variant,
    ch: Option<Channel>,
    job_open: bool,
    device: Option<Inquiry>,
    notices: Option<Notices>,
    registered: Registered,
    sheet_wait: Duration,
    /// A press ended the last scan: the status may go on showing it, and it starts no new one.
    answered: bool,
    switch: Switch,
    _heartbeat: Tasks,
}

impl Ix500 {
    /// Registers and opens the scan channel (see the module documentation). `found` is the
    /// scanner's search reply, if it answered.
    pub(crate) async fn open(
        ep: Endpoint,
        id: &Identity,
        host_ip: Ipv4Addr,
        model: &'static Model,
        found: Option<&Discovery>,
        access: &Access,
    ) -> Result<Ix500, Error> {
        let variant = vens::variant(model)
            .ok_or_else(|| Error::Protocol(format!("{} is not an older VENS model", model.name)))?;
        let facts = facts(found, access);
        // the listener binds the identity's port first: that port is announced and registered
        let notices = Notices::start(host_ip, ep.ip, id.host_port).await;
        let host_port = notices.as_ref().map_or(id.host_port, |n| n.port);
        let registered = register(&ep, id, host_ip, host_port, &facts, access).await?;
        let heartbeat = heartbeat(&ep, host_ip, id.host_mac).await?;
        // scansnack device.py `_register`: INQUIRY and C2 on a scan channel after registering
        let mut ch = Channel::connect(&ep, id.host_mac).await?;
        let inquiry = ch
            .cmd(&lectoscan_proto::scsi::cdb::inquiry(), 0x60, &[], CMD_T)
            .await?;
        ch.cmd(&cdb::status(), u32::from(STATUS_LEN), &[], CMD_T)
            .await?;
        Ok(Ix500 {
            ep,
            mac: id.host_mac,
            model,
            variant,
            ch: Some(ch),
            job_open: false,
            device: parse_inquiry(&inquiry.data),
            notices,
            registered,
            sheet_wait: access.sheet_wait,
            answered: false,
            switch: Switch::default(),
            _heartbeat: heartbeat,
        })
    }

    /// The model (iX500, iX100, iX110).
    pub(crate) fn model(&self) -> &'static Model {
        self.model
    }

    /// How the registration was made.
    pub(crate) fn registered(&self) -> &Registered {
        &self.registered
    }

    /// Whether a Scan button notice came since the last call.
    pub(crate) fn take_button_press(&self) -> bool {
        self.notices
            .as_ref()
            .is_some_and(|n| n.presses.swap(0, Ordering::SeqCst) > 0)
    }

    /// Whether the notices are listened for (the port was free).
    pub(crate) fn listens_for_button(&self) -> bool {
        self.notices.is_some()
    }

    /// Whether the power-on notice is listened for.
    pub(crate) fn listens_for_power_on(&self) -> bool {
        self.notices.as_ref().is_some_and(|n| n.startup)
    }

    /// Model and firmware from the INQUIRY answer.
    pub(crate) fn device(&self) -> Option<&Inquiry> {
        self.device.as_ref()
    }

    /// Ends the session: an open job is released with `D6`, then the registration with `0x12`
    /// (no answer needed).
    pub(crate) async fn close(mut self) -> Result<(), Error> {
        let job = if self.job_open {
            self.close_job().await
        } else {
            Ok(())
        };
        self.ch = None;
        let _ = wire::control(&self.ep, CMD_RELEASE, &[], self.mac, RELEASE_EXTRA, QUICK_T).await;
        job
    }

    fn lost(&self) -> bool {
        self.notices
            .as_ref()
            .is_some_and(|n| n.lost.load(Ordering::SeqCst))
    }

    fn ch(&mut self) -> Result<&mut Channel, Error> {
        self.ch
            .as_mut()
            .ok_or_else(|| Error::Protocol("channel not connected".into()))
    }

    async fn ensure_channel(&mut self) -> Result<(), Error> {
        if self.ch.as_ref().is_none_or(Channel::is_poisoned) {
            // one scan connection at a time: close the old one first
            self.ch = None;
            self.ch = Some(Channel::connect(&self.ep, self.mac).await?);
        }
        Ok(())
    }

    async fn c2(&mut self) -> Result<Status, Error> {
        let r = self
            .ch()?
            .cmd(&cdb::status(), u32::from(STATUS_LEN), &[], CMD_T)
            .await?;
        if r.status != 0 {
            return Err(Error::Scanner(self.sense().await?));
        }
        let mut data = r.data;
        // byte 14 is the iX1600's job byte, which `Status::button_requested` reads too; what it
        // holds on these models is not known, so only the byte 4 pulse (SANE's scan switch)
        // stands for the button
        if let Some(b) = data.get_mut(14) {
            *b = 0;
        }
        let on = data.get(4).is_some_and(|b| b & 1 != 0);
        self.switch.pressed |= on && self.switch.released;
        self.switch.released = !on;
        Ok(Status(data))
    }

    /// The `C2` status (0x20 bytes: feeder at byte 3 bit 7, the Scan button at byte 4 bit 0).
    /// After a power notice the registration is gone: an error, so the caller opens a new
    /// session.
    pub(crate) async fn status(&mut self) -> Result<Status, Error> {
        if self.lost() {
            return Err(Error::Protocol(
                "the scanner was turned off or on; it has to be registered again".into(),
            ));
        }
        self.ensure_channel().await?;
        let mut st = self.c2().await?;
        if self.answered {
            if st.button_requested() {
                st.0[4] &= !1;
            } else {
                self.answered = false;
            }
        }
        Ok(st)
    }

    /// The page counters (`D9`; iX500 only).
    pub(crate) async fn read_counters(&mut self) -> Result<Counters, Error> {
        if !self.model.counters {
            return Err(Error::NotSupported {
                model: self.model.name,
                what: "page counters",
            });
        }
        self.ensure_channel().await?;
        if self.job_open {
            self.close_job().await?;
        }
        let r = self
            .ch()?
            .cmd(&cdb::counters(), COUNTERS_LEN, &[], COUNTERS_T)
            .await?;
        if r.status != 0 {
            return Err(Error::Scanner(self.sense().await?));
        }
        parse_counters(&r.data).ok_or_else(|| {
            Error::Protocol(format!(
                "page counters: reply of {} bytes, 12 needed",
                r.data.len()
            ))
        })
    }

    async fn sense(&mut self) -> Result<Sense, Error> {
        let r = self
            .ch()?
            .cmd(&lectoscan_proto::scsi::cdb::request_sense(), 18, &[], CMD_T)
            .await?;
        parse_sense(&r.data).ok_or_else(|| Error::Protocol("sense data unreadable".into()))
    }

    async fn checked(&mut self, cdb: &[u8], in_len: u32, out: &[u8]) -> Result<(), Error> {
        let r = self.ch()?.cmd(cdb, in_len, out, CMD_T).await?;
        if r.status != 0 {
            return Err(Error::Scanner(self.sense().await?));
        }
        Ok(())
    }

    /// Releases the job with `D6` on a new connection, as ScanSnap Home ends every scan
    /// (scansnack `scanner.py` `release`); the iX100 sends `C2` and `D8` first
    /// (`ix100/scanner.py` `release`). The new connection stays for the status polls.
    async fn close_job(&mut self) -> Result<(), Error> {
        self.ch = None;
        self.ch = Some(Channel::connect(&self.ep, self.mac).await?);
        if self.variant == Variant::Ix100 {
            let _ = self
                .ch()?
                .cmd(&cdb::status(), u32::from(STATUS_LEN), &[], CMD_T)
                .await;
            self.ensure_channel().await?;
            let _ = self
                .ch()?
                .cmd(&lectoscan_proto::scsi::cdb::start(), 0, &[], CMD_T)
                .await;
            self.ensure_channel().await?;
        }
        self.checked(&lectoscan_proto::scsi::cdb::release(), 0, &[])
            .await?;
        self.job_open = false;
        Ok(())
    }

    /// Closes a job a dropped scan left open.
    pub(crate) async fn release(&mut self) -> Result<(), Error> {
        if self.job_open {
            self.close_job().await?;
            // pressed during that scan, not for the next one
            self.take_button_press();
        }
        Ok(())
    }

    /// Scans every sheet; each page goes to `on_page` as soon as its sheet is read. The job is
    /// always released afterwards.
    pub(crate) async fn scan_until(
        &mut self,
        settings: ScanSettings,
        stop: &Stop,
        on_page: &mut (dyn FnMut(Page) + Send),
    ) -> Result<(), Error> {
        if self.lost() {
            return Err(Error::Protocol(
                "the scanner was turned off or on; it has to be registered again".into(),
            ));
        }
        self.ensure_channel().await?;
        if self.job_open {
            self.close_job().await?;
        }
        // this scan answers the presses made before it
        self.take_button_press();
        self.answered = false;
        self.switch = Switch::default();
        self.job_open = true;
        let presses = self.notices.as_ref().map(|n| n.presses.clone());
        let on_page = &mut first_forgets(presses, on_page);
        let result = match self.variant {
            Variant::Ix500 => self.run_ix500(settings, stop, on_page).await,
            Variant::Ix100 => self.run_ix100(settings, stop, on_page).await,
        };
        let _ = self.close_job().await;
        if result.is_err() {
            self.take_button_press();
        }
        result
    }

    /// `D5`, `D8`, `E9`, `D4` (the iX100: these, then `C2`, `03`; the iX500 starts with a `C2`).
    async fn start_job(&mut self, settings: ScanSettings) -> Result<(), Error> {
        let v = self.variant;
        let dpi = self.model.nearest_dpi(settings.dpi);
        use lectoscan_proto::scsi::cdb as c;
        if v == Variant::Ix500 {
            self.c2().await?;
        }
        self.checked(&cdb::open_session(), 8, &[0; 8]).await?;
        self.checked(&c::start(), 0, &[]).await?;
        self.checked(&c::set_window(), 0, &vens::window_block(v, dpi))
            .await?;
        self.checked(
            &c::set_mode(),
            0,
            &vens::mode_block(v, dpi, settings.double_feed),
        )
        .await?;
        self.c2().await?;
        // its answer is not needed (scansnack scanner.py `Scanner.scan`)
        self.ch()?.cmd(&c::request_sense(), 18, &[], CMD_T).await?;
        Ok(())
    }

    /// `E0`: `Ok(true)` when a sheet was fed, `Ok(false)` for an empty feeder after `sheet`
    /// sheets ([`Error::FeederEmpty`] before the first), nothing fed once `stop` is asked for
    /// (see [`Stop::runs_out`]).
    async fn feed(&mut self, sheet: u32, stop: &Stop) -> Result<bool, Error> {
        if stop.asked() && !stop.runs_out() {
            return Err(Error::Cancelled);
        }
        if sheet >= MAX_SHEETS {
            return Err(Error::Protocol(format!(
                "more than {MAX_SHEETS} sheets in one scan; scan stopped"
            )));
        }
        let r = self
            .ch()?
            .cmd(&lectoscan_proto::scsi::cdb::feed(), 0, &[], FEED_T)
            .await?;
        if r.status == 0 {
            stop.heard();
            // the iX100 takes one sheet at a time, put in by hand
            if self.variant == Variant::Ix500 {
                stop.set_runs_out();
            }
            return Ok(true);
        }
        let sense = self.sense().await?;
        match (sense.is_feeder_empty(), sheet) {
            (true, 0) => Err(Error::FeederEmpty),
            (true, _) => Ok(false),
            _ => Err(Error::Scanner(sense)),
        }
    }

    /// The iX500 (scansnack `scanner.py` `Scanner.scan`): per sheet `E0`, the front image, the
    /// back image, the image info with the back's index, `C2`.
    async fn run_ix500(
        &mut self,
        settings: ScanSettings,
        stop: &Stop,
        on_page: &mut (dyn FnMut(Page) + Send),
    ) -> Result<(), Error> {
        self.start_job(settings).await?;
        let mut index = 0u8;
        let mut sheet = 0u32;
        while self.feed(sheet, stop).await? {
            sheet += 1;
            let mut front = self.read_image(false, index, stop).await?;
            let mut back = self.read_image(true, index.wrapping_add(1), stop).await?;
            let size = self.image_size(index.wrapping_add(1)).await?;
            self.c2().await?;
            let front_size = page_size(&mut front, size)?;
            let back_size = page_size(&mut back, size)?;
            on_page(page(Side::Front, sheet, front, front_size));
            if settings.duplex {
                on_page(page(Side::Back, sheet, back, back_size));
            }
            // UNVERIFIED in scansnack: the one-byte index after 128 sheets (wraps at 256)
            index = index.wrapping_add(2);
        }
        Ok(())
    }

    /// The iX100 (scansnack `ix100/scanner.py` `Scanner.scan`): per sheet `E0`, the image,
    /// `C2`, the image info, `C2`; then up to [`NEXT_SHEET_WAIT`] for another sheet in the feed
    /// slot (byte 3 bit 7 of `C2` clears), as there is no end-of-batch signal.
    async fn run_ix100(
        &mut self,
        settings: ScanSettings,
        stop: &Stop,
        on_page: &mut (dyn FnMut(Page) + Send),
    ) -> Result<(), Error> {
        self.start_job(settings).await?;
        let mut sheet = 0u32;
        while self.feed(sheet, stop).await? {
            sheet += 1;
            // what was pressed before a sheet was for that sheet
            self.switch.pressed = false;
            let mut jpeg = self.read_image(false, 0, stop).await?;
            self.c2().await?;
            let size = self.image_size(0).await?;
            self.c2().await?;
            let size = page_size(&mut jpeg, size)?;
            on_page(page(Side::Front, sheet, jpeg, size));
            if !self.next_sheet(stop).await? {
                break;
            }
        }
        Ok(())
    }

    /// Waits for another sheet; `false` when the stack is over: nobody put one in, the Scan
    /// button was pressed again, or `stop` was asked for while nothing but the wait was left.
    async fn next_sheet(&mut self, stop: &Stop) -> Result<bool, Error> {
        if stop.asked() {
            return Err(Error::Cancelled);
        }
        let wait = stop
            .sheet_wait()
            .map_or(self.sheet_wait, |w| w.min(self.sheet_wait));
        let deadline = tokio::time::Instant::now() + wait;
        loop {
            let st = self.c2().await?;
            let noticed = self.take_button_press();
            if st.paper_loaded() {
                stop.set_between(false);
                return Ok(true);
            }
            if noticed || self.switch.pressed {
                self.answered = true;
                return Ok(false);
            }
            if stop.asked() || tokio::time::Instant::now() >= deadline {
                return Ok(false);
            }
            stop.set_between(true);
            tokio::time::sleep(NEXT_SHEET_POLL).await;
        }
    }

    /// One side, chunk by chunk: every READ answers `[index, chunk]` and a part of the JPEG; the
    /// last one comes with CHECK CONDITION and EOM (scansnack `scanner.py` `_read_image`). The
    /// iX100's payload is searched for the JPEG markers (`ix100/scanner.py` `_extract_jpeg`).
    async fn read_image(&mut self, back: bool, index: u8, stop: &Stop) -> Result<Vec<u8>, Error> {
        let mut jpeg = Vec::new();
        for chunk in 0..=u8::MAX {
            let r = self
                .ch()?
                .cmd(&cdb::read(back, index), READ_LEN, &[], FEED_T)
                .await?;
            let sense = if r.status != 0 {
                let s = self.sense().await?;
                if !s.eom {
                    // a jam or a double feed: the sense says why, not the chunk header
                    return Err(Error::Scanner(s));
                }
                Some(s)
            } else {
                None
            };
            match self.variant {
                Variant::Ix500 => {
                    let want = [index, chunk];
                    if r.data.get(..2) != Some(&want[..]) {
                        return Err(Error::Protocol(format!(
                            "unexpected chunk header {:02x?} instead of {want:02x?}",
                            r.data.get(..2).unwrap_or_default()
                        )));
                    }
                }
                Variant::Ix100 if r.data.len() < 2 => {
                    return Err(Error::Protocol("image chunk without data".into()));
                }
                Variant::Ix100 => {}
            }
            stop.heard();
            add_chunk(&mut jpeg, &r.data[2..])?;
            if sense.is_some() {
                if self.variant == Variant::Ix100 {
                    jpeg = vens::extract_jpeg(&jpeg)
                        .ok_or_else(|| Error::Protocol("no JPEG in the image data".into()))?
                        .to_vec();
                }
                return Ok(jpeg);
            }
        }
        Err(Error::Protocol("too many image chunks".into()))
    }

    /// The real size of the sheet's pages from the image info, `None` when the block has none.
    async fn image_size(&mut self, index: u8) -> Result<Option<(u32, u32)>, Error> {
        let info = cdb::image_info(self.variant == Variant::Ix100, index);
        let r = self.ch()?.cmd(&info, 0x20, &[], CMD_T).await?;
        if r.status != 0 {
            return Err(Error::Scanner(self.sense().await?));
        }
        Ok(vens::image_size(self.variant, &r.data))
    }
}

fn page(side: Side, sheet: u32, jpeg: Vec<u8>, (width, height): (u32, u32)) -> Page {
    Page {
        side,
        sheet,
        jpeg,
        width,
        height,
    }
}

/// A page's size from the image info, the JPEG's height fixed to it; without usable info the
/// JPEG's own size.
fn page_size(jpeg: &mut [u8], info: Option<(u32, u32)>) -> Result<(u32, u32), Error> {
    match info {
        Some((w, h)) => {
            image::fix_jpeg_height(jpeg, h);
            Ok((w, h))
        }
        None => image::jpeg_size(jpeg)
            .ok_or_else(|| Error::Protocol("image size missing in image info and JPEG".into())),
    }
}

fn add_chunk(jpeg: &mut Vec<u8>, chunk: &[u8]) -> Result<(), Error> {
    if chunk.len() > MAX_PAGE_BYTES.saturating_sub(jpeg.len()) {
        return Err(Error::Protocol(format!(
            "page larger than {} MiB; scan stopped",
            MAX_PAGE_BYTES >> 20
        )));
    }
    jpeg.extend_from_slice(chunk);
    Ok(())
}

/// What a pairing found out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paired {
    /// The model.
    pub model: &'static Model,
    /// How the registration was made.
    pub registered: Registered,
}

/// "Pairs" with an iX500, iX100 or iX110: there is nothing to write on these scanners, so this
/// is one registration that has to succeed (it keeps the host ID that worked in `access`'s
/// file), released at once.
pub async fn pair(
    ep: Endpoint,
    id: &Identity,
    model: &'static Model,
    access: &Access,
) -> Result<Paired, Error> {
    let host_ip = crate::session::local_ip(&ep)?;
    let found = crate::session::discover(&ep, id.host_mac, host_ip).await;
    let s = Ix500::open(ep, id, host_ip, model, found.as_ref(), access).await?;
    let registered = s.registered().clone();
    s.close().await?;
    Ok(Paired { model, registered })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_kept_file_round_trips() {
        let dir = std::env::temp_dir().join(format!("lectoscan-ix500-{}", std::process::id()));
        let path = dir.join("ix500.json");
        let a = Access::file(&path);
        assert_eq!((a.get("TEST000005"), a.last()), (None, None));
        let k = Known {
            host_id: "0102030405060000".into(),
            mode: "pc".into(),
            interface_version: 6,
        };
        a.put("TEST000005", k.clone()).unwrap();
        assert_eq!(a.get("TEST000005"), Some(k));
        assert_eq!(a.last().as_deref(), Some("TEST000005"));
        a.forget_all().unwrap();
        assert_eq!((a.get("TEST000005"), a.last()), (None, None));
        let _ = std::fs::remove_dir_all(&dir);
        // without a file nothing is kept and nothing fails
        Access::none()
            .put(
                "X",
                Known {
                    host_id: String::new(),
                    mode: "connect".into(),
                    interface_version: 6,
                },
            )
            .unwrap();
    }

    #[test]
    fn host_ids_are_read_back() {
        assert_eq!(unhex8("0102030405060000"), Some([1, 2, 3, 4, 5, 6, 0, 0]));
        assert_eq!(unhex8("0102"), None);
        assert_eq!(unhex8("zz02030405060000"), None);
        assert_eq!(hex(&[0xab, 1]), "ab01");
    }

    #[test]
    fn the_log_line_names_no_secrets() {
        let r = Registered {
            serial: Some("TEST000005".into()),
            mode: ReserveMode::Pc,
            host_id_from: HostIdFrom::Scanner,
            password_entered: false,
        };
        let line = r.describe();
        assert!(line.contains("as ScanSnap Home does") && line.contains("serial number"));
        assert!(!line.contains("TEST000005"));
    }
}
