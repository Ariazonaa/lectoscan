//! The ScanSnap iX1300: sessions and scans in the newer `VENS` layout, next to the `ssNR` tunnel
//! of the iX1500 and iX1600 and the HTTPS API of the iX2500. The bytes are in
//! [`lectoscan_proto::ix1300`]; facts and their sections come from ix1300-wifi's `PROTOCOL.md`
//! (MIT, <https://github.com/zer0pwned/ix1300-wifi>, commit `22b4592`) and scansnap-vens
//! (Apache-2.0 OR MIT, <https://github.com/P4suta/scansnap-vens>, commit `8c8c312`). Not tried on
//! a real iX1300 yet.
//!
//! - Opening ([`Ix1300::open`]): Port1 (TCP 53218) is connected, `INQUIRY` names the model and
//!   firmware, `C2` the host ID the scanner has registered (both work before a reservation,
//!   PROTOCOL.md 7.3). Without one the scanner was never set up with ScanSnap Home:
//!   [`Error::NoHostId`]. The scanner is then reserved on Port2 (TCP 53219) with that ID and the
//!   UDP port the Scan button notices go to (PROTOCOL.md 5.3); scansnap-vens does the same
//!   (`docs/adr/reuse-the-registered-host-identifier.md`). Lectoscan never writes a host ID.
//! - The reservation is held for the whole session: only its holder gets the Scan button
//!   (PROTOCOL.md 6). A keep-alive round every 15 s, up to three datagrams half a second apart
//!   until the scanner answers, keeps it (PROTOCOL.md 5.3). Two rounds without an answer, a
//!   "forced release" or a "power off" notice end the session: the status read then fails and
//!   the app opens a new one.
//! - Scanning ([`Ix1300::scan_until`]): `C2` tells where the paper is (top chute, front slot or
//!   none; PROTOCOL.md 2.1), then `D8`, `E9`, `D4`, `C2`, `D5`, and per sheet `E0`, the front's
//!   READs and pixel size, the back's READs and pixel size, then `D6` (PROTOCOL.md 8.1). Each
//!   JPEG gets the real height from the pixel size (PROTOCOL.md 8.4) and goes into the same page
//!   pipeline as the other models' pages.
//! - Closing releases the scanner, so ScanSnap Home can reserve it again (PROTOCOL.md 5.4).

use std::io;
use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};
use std::time::Duration;

use lectoscan_proto::image::{fix_jpeg_height, jpeg_size};
use lectoscan_proto::ix1300::{
    self as proto, BUSY, CHECK_CONDITION, GOOD, HwStatus, PaperPath, Refusal, Repeats, Reserve,
    cdb, code,
};
use lectoscan_proto::model::IX1300;
use lectoscan_proto::probe::Discovery;
use lectoscan_proto::scsi::{Inquiry, Sense, Side, parse_inquiry, parse_sense};
use lectoscan_proto::{ScanSettings, Status};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpStream, UdpSocket};
use tokio::task::JoinHandle;
use tokio::time::Instant;

use crate::error::Step;
use crate::session::{MAX_PAGE_BYTES, MAX_SHEETS, first_forgets, registration_time};
use crate::{Endpoint, Error, Identity, Page, Stop};

/// Limit for connecting, the greeting and every ordinary command.
const CMD_T: Duration = Duration::from_secs(5);
/// Limit for `E0` (feed) and `READ`: a long receipt takes a while (PROTOCOL.md 8.4: 825 mm in
/// 12 s).
const FEED_T: Duration = Duration::from_secs(30);
/// Pause before a command answered "busy" is sent again (PROTOCOL.md 8.1: "a short time";
/// scansnap-vens `docs/scan-rules.md`: 100 ms) and before a READ answered 3/80/13 is repeated
/// (PROTOCOL.md 8.3: 0.1 s).
const RETRY_PAUSE: Duration = Duration::from_millis(100);
/// Repeats of one command while the scanner says "busy" or "no data yet" (scansnap-vens
/// `docs/scan-rules.md`: 100 each).
const RETRIES: u32 = 100;
/// Gap between two keep-alive datagrams of one round (PROTOCOL.md 5.3).
const KEEPALIVE_GAP: Duration = Duration::from_millis(500);

/// Timings of a session; shorter in tests.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Timing {
    /// Time between two keep-alive rounds.
    pub keepalive: Duration,
}

impl Timing {
    /// The scanner's timings: a keep-alive round every 15 s (PROTOCOL.md 5.3).
    pub(crate) const REAL: Timing = Timing {
        keepalive: Duration::from_secs(proto::KEEPALIVE_EVERY_S),
    };
}

async fn connect(ip: Ipv4Addr, port: u16) -> Result<TcpStream, Error> {
    let s = tokio::time::timeout(CMD_T, TcpStream::connect((ip, port)))
        .await
        .map_err(|_| Error::Timeout(Step::Connect))?
        .map_err(Error::Unreachable)?;
    s.set_nodelay(true).map_err(Error::Unreachable)?;
    Ok(s)
}

/// Reads exactly `buf.len()` bytes within `limit`; a closed connection is a protocol error.
async fn read_exact(
    s: &mut TcpStream,
    buf: &mut [u8],
    limit: Duration,
    step: Step,
) -> Result<(), Error> {
    match tokio::time::timeout(limit, s.read_exact(buf)).await {
        Err(_) => Err(Error::Timeout(step)),
        Ok(Err(e)) if e.kind() == io::ErrorKind::UnexpectedEof => {
            Err(Error::Protocol("the scanner closed the connection".into()))
        }
        Ok(Err(e)) => Err(Error::Unreachable(e)),
        Ok(Ok(_)) => Ok(()),
    }
}

/// Reads and checks the 16-byte greeting (PROTOCOL.md 4).
async fn greeting(s: &mut TcpStream) -> Result<(), Error> {
    let mut g = [0u8; proto::GREETING_LEN];
    read_exact(s, &mut g, CMD_T, Step::Greeting).await?;
    if !proto::greeting_ok(&g) {
        return Err(Error::Protocol(format!("unexpected greeting {g:02x?}")));
    }
    Ok(())
}

/// One message on Port2 (reservation or release): connect, greeting, send, read the reply of
/// `reply_len` bytes. `None` when the scanner closes or stays silent.
async fn port2(ep: &Endpoint, msg: &[u8], reply_len: usize) -> Result<Option<i32>, Error> {
    let mut s = connect(ep.ip, ep.control_port).await?;
    greeting(&mut s).await?;
    tokio::time::timeout(CMD_T, s.write_all(msg))
        .await
        .map_err(|_| Error::Timeout(Step::SendControl))?
        .map_err(Error::Unreachable)?;
    let mut r = vec![0u8; reply_len];
    match read_exact(&mut s, &mut r, CMD_T, Step::SendControl).await {
        Ok(()) => Ok(proto::reply_result(&r, reply_len)),
        Err(Error::Timeout(_) | Error::Protocol(_)) => Ok(None),
        Err(e) => Err(e),
    }
}

/// A Port1 reply: SCSI status and data-in.
#[derive(Debug)]
struct Reply {
    status: u32,
    data: Vec<u8>,
}

/// The command connection, Port1 (TCP 53218): one SCSI command per frame (PROTOCOL.md 7).
#[derive(Debug)]
struct Port1 {
    stream: TcpStream,
    mac: [u8; 6],
    host_ip: Ipv4Addr,
    /// Set while a command waits for its reply: a late reply may still come, so after a failed or
    /// dropped command the connection is opened anew.
    poisoned: bool,
}

impl Port1 {
    async fn connect(ep: &Endpoint, mac: [u8; 6], host_ip: Ipv4Addr) -> Result<Port1, Error> {
        let mut stream = connect(ep.ip, ep.scan_port).await?;
        greeting(&mut stream).await?;
        Ok(Port1 {
            stream,
            mac,
            host_ip,
            poisoned: false,
        })
    }

    async fn cmd(
        &mut self,
        cdb: &[u8],
        in_len: u32,
        out: &[u8],
        limit: Duration,
    ) -> Result<Reply, Error> {
        if self.poisoned {
            return Err(Error::Protocol("channel unusable after a timeout".into()));
        }
        self.poisoned = true;
        let frame = proto::scsi_frame(cdb, in_len, out, self.mac, self.host_ip);
        tokio::time::timeout(limit, self.stream.write_all(&frame))
            .await
            .map_err(|_| Error::Timeout(Step::SendScsi))?
            .map_err(Error::Unreachable)?;
        let mut head = [0u8; proto::REPLY_HEADER];
        read_exact(&mut self.stream, &mut head, limit, Step::ScsiReply).await?;
        let h = proto::parse_reply_header(&head)
            .ok_or_else(|| Error::Protocol(format!("unexpected reply header {head:02x?}")))?;
        if h.frame_status != 0 {
            return Err(Error::Protocol(format!(
                "command {:02X}: frame status {}",
                cdb[0], h.frame_status
            )));
        }
        let len = h.total as usize - proto::REPLY_HEADER;
        // a reply may carry a few bytes more than asked for (the READ prefix), never much more
        if len > in_len as usize + proto::REPLY_SLACK {
            return Err(Error::Protocol(format!(
                "command {:02X}: reply of {len} bytes for {in_len} asked for",
                cdb[0]
            )));
        }
        let mut data = vec![0u8; len];
        read_exact(&mut self.stream, &mut data, limit, Step::ScsiReply).await?;
        self.poisoned = false;
        Ok(Reply {
            status: h.scsi_status,
            data,
        })
    }
}

/// How the session ended on the scanner's side.
const LIVE: u8 = 0;
const POWERED_OFF: u8 = 1;
const RELEASED: u8 = 2;

/// Listens for the scanner's trigger datagrams (Scan button, power off, forced release) on the
/// trigger port; stops when dropped.
#[derive(Debug)]
struct Triggers {
    presses: Arc<AtomicU32>,
    ended: Arc<AtomicU8>,
    port: u16,
    task: JoinHandle<()>,
}

impl Drop for Triggers {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Triggers {
    /// Listens on `local:port` (ScanSnap Home's default 55265 from the identity) or, if that
    /// port is taken (ScanSnap Home may hold it), on any free port: the reservation names the
    /// port, so any port works.
    async fn start(local: Ipv4Addr, scanner: Ipv4Addr, port: u16) -> Result<Triggers, Error> {
        let sock = match UdpSocket::bind((local, port)).await {
            Ok(s) => s,
            Err(_) => UdpSocket::bind((local, 0))
                .await
                .map_err(Error::Unreachable)?,
        };
        let port = sock.local_addr().map_err(Error::Unreachable)?.port();
        let presses = Arc::new(AtomicU32::new(0));
        let ended = Arc::new(AtomicU8::new(LIVE));
        let (p, e) = (presses.clone(), ended.clone());
        let task = tokio::spawn(async move {
            let mut buf = [0u8; 512];
            let mut repeats = Repeats::default();
            loop {
                let Ok((n, from)) = sock.recv_from(&mut buf).await else {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                    continue;
                };
                if from.ip() != IpAddr::V4(scanner) {
                    continue;
                }
                let Some(t) = proto::parse_trigger(&buf[..n]) else {
                    continue;
                };
                if !repeats.first(&t) {
                    continue;
                }
                match t.code {
                    // a long press is a press too: Lectoscan has one action for the button
                    code::SCAN => {
                        p.fetch_add(1, Ordering::SeqCst);
                    }
                    code::POWER_OFF => e.store(POWERED_OFF, Ordering::SeqCst),
                    code::FORCED_RELEASE => e.store(RELEASED, Ordering::SeqCst),
                    _ => {}
                }
            }
        });
        Ok(Triggers {
            presses,
            ended,
            port,
            task,
        })
    }

    fn take(&self) -> bool {
        self.presses.swap(0, Ordering::SeqCst) > 0
    }
}

/// The keep-alive task; stops when dropped.
#[derive(Debug)]
struct KeepAlive {
    /// Set once two rounds in a row got no answer.
    lost: Arc<AtomicBool>,
    task: JoinHandle<()>,
}

impl Drop for KeepAlive {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl KeepAlive {
    /// A round every `every`: up to three keep-alives half a second apart until the scanner
    /// answers (PROTOCOL.md 5.3; vens-core `keepalive.rs` `Schedule`). The first round starts at
    /// once.
    async fn start(
        host_ip: Ipv4Addr,
        mac: [u8; 6],
        to: (Ipv4Addr, u16),
        every: Duration,
    ) -> Result<KeepAlive, Error> {
        let sock = UdpSocket::bind((host_ip, 0))
            .await
            .map_err(Error::Unreachable)?;
        let pkt = proto::probe(true, host_ip, mac);
        let lost = Arc::new(AtomicBool::new(false));
        let flag = lost.clone();
        let task = tokio::spawn(async move {
            let mut buf = [0u8; 512];
            let mut missed = 0u32;
            loop {
                let round = Instant::now();
                let mut answered = false;
                for _ in 0..proto::KEEPALIVE_TRIES {
                    let _ = sock.send_to(&pkt, to).await;
                    let until = Instant::now() + KEEPALIVE_GAP;
                    while let Ok(Ok((n, _))) =
                        tokio::time::timeout_at(until, sock.recv_from(&mut buf)).await
                    {
                        if proto::is_keepalive_reply(&buf[..n]) {
                            answered = true;
                            break;
                        }
                    }
                    if answered {
                        break;
                    }
                }
                missed = if answered { 0 } else { missed + 1 };
                if missed >= 2 {
                    flag.store(true, Ordering::SeqCst);
                }
                tokio::time::sleep_until(round + every).await;
            }
        });
        Ok(KeepAlive { lost, task })
    }

    fn lost(&self) -> bool {
        self.lost.load(Ordering::SeqCst)
    }
}

/// The reservation for this host with the scanner's registered host ID (PROTOCOL.md 5.3): local
/// time and its offset from UTC in seconds, east positive (ix1300-wifi `protocol.py`
/// `reserve_message`).
fn reservation(mac: [u8; 6], host_ip: Ipv4Addr, trigger_port: u16, host_id: [u8; 8]) -> Reserve {
    let (local_time, bias) = registration_time();
    Reserve {
        host_mac: mac,
        host_ip,
        trigger_port,
        host_id,
        local_time,
        utc_offset_s: -bias,
    }
}

/// The error for a refused reservation.
fn refused(r: Refusal) -> Error {
    match r {
        Refusal::Occupied => Error::Busy,
        Refusal::NotRegistered | Refusal::InvalidId => Error::NoHostId,
        Refusal::PasswordNeeded | Refusal::WrongPassword => password_unsupported(),
        other => Error::Rejected(format!("reservation refused: {}", other.text())),
    }
}

fn password_unsupported() -> Error {
    Error::NotSupported {
        model: IX1300.name,
        what: "a scanner password",
    }
}

/// An open session with an iX1300, holding its reservation.
#[derive(Debug)]
pub(crate) struct Ix1300 {
    ep: Endpoint,
    mac: [u8; 6],
    host_ip: Ipv4Addr,
    /// `None` while a reconnect is under way or has failed.
    ch: Option<Port1>,
    job_open: bool,
    device: Option<Inquiry>,
    triggers: Triggers,
    keepalive: KeepAlive,
}

impl Ix1300 {
    /// Opens a session with the iX1300 at `ep` (see the module documentation). `found` is its
    /// search reply, if it answered: a scanner asking for a password is refused before anything
    /// is sent (not supported yet).
    pub(crate) async fn open(
        ep: Endpoint,
        id: &Identity,
        host_ip: Ipv4Addr,
        found: Option<&Discovery>,
    ) -> Result<Ix1300, Error> {
        Self::open_timed(ep, id, host_ip, found, Timing::REAL).await
    }

    pub(crate) async fn open_timed(
        ep: Endpoint,
        id: &Identity,
        host_ip: Ipv4Addr,
        found: Option<&Discovery>,
        timing: Timing,
    ) -> Result<Ix1300, Error> {
        if found.is_some_and(|d| d.password == Some(true)) {
            return Err(password_unsupported());
        }
        let mac = id.host_mac;
        let mut ch = Port1::connect(&ep, mac, host_ip).await?;
        let inquiry = ch.cmd(&cdb::inquiry(), 0x60, &[], CMD_T).await?;
        let device = (inquiry.status == GOOD)
            .then(|| parse_inquiry(&inquiry.data))
            .flatten();
        let st = ch
            .cmd(&cdb::status(), proto::STATUS_LEN as u32, &[], CMD_T)
            .await?;
        if st.status != GOOD {
            // no REQUEST SENSE before a reservation: it closes the connection (PROTOCOL.md 7.3)
            return Err(Error::Rejected(format!(
                "the scanner refused its status (SCSI status {})",
                st.status
            )));
        }
        let host_id = HwStatus(st.data).host_id().ok_or(Error::NoHostId)?;
        let triggers = Triggers::start(host_ip, ep.ip, id.host_port).await?;
        let msg = proto::reserve(&reservation(mac, host_ip, triggers.port, host_id));
        match port2(&ep, &msg, proto::RESERVE_REPLY_LEN).await? {
            Some(0) => {}
            Some(n) => return Err(Refusal::of(n).map_or(Error::Busy, refused)),
            None => return Err(Error::Busy),
        }
        let keepalive =
            KeepAlive::start(host_ip, mac, (ep.ip, ep.discovery_port), timing.keepalive).await?;
        Ok(Ix1300 {
            ep,
            mac,
            host_ip,
            ch: Some(ch),
            job_open: false,
            device,
            triggers,
            keepalive,
        })
    }

    /// Model and firmware from the INQUIRY answer (e.g. `ScanSnap iX1300`, `0J00`).
    pub(crate) fn device(&self) -> Option<&Inquiry> {
        self.device.as_ref()
    }

    /// Whether the Scan button was pressed since the last call (a trigger datagram).
    pub(crate) fn take_button_press(&self) -> bool {
        self.triggers.take()
    }

    /// The page counters: no read is documented for the iX1300.
    pub(crate) fn read_counters(&self) -> Error {
        Error::NotSupported {
            model: IX1300.name,
            what: "page counters",
        }
    }

    /// Whether the scanner ended the reservation: it turned itself off, released it by force, or
    /// stopped answering the keep-alive.
    fn ended(&self) -> Option<Error> {
        match self.triggers.ended.load(Ordering::SeqCst) {
            POWERED_OFF => Some(Error::Unreachable(io::Error::new(
                io::ErrorKind::NotConnected,
                "the scanner turned itself off",
            ))),
            RELEASED => Some(Error::Busy),
            _ if self.keepalive.lost() => Some(Error::Busy),
            _ => None,
        }
    }

    async fn ensure_channel(&mut self) -> Result<&mut Port1, Error> {
        if self.ch.as_ref().is_none_or(|c| c.poisoned) {
            self.ch = None;
            self.ch = Some(Port1::connect(&self.ep, self.mac, self.host_ip).await?);
        }
        self.ch
            .as_mut()
            .ok_or_else(|| Error::Protocol("channel not connected".into()))
    }

    async fn cmd(
        &mut self,
        cdb: &[u8],
        in_len: u32,
        out: &[u8],
        limit: Duration,
    ) -> Result<Reply, Error> {
        self.ensure_channel()
            .await?
            .cmd(cdb, in_len, out, limit)
            .await
    }

    async fn sense(&mut self) -> Result<Sense, Error> {
        let r = self.cmd(&cdb::request_sense(), 18, &[], CMD_T).await?;
        parse_sense(&r.data).ok_or_else(|| Error::Protocol("sense data unreadable".into()))
    }

    /// A command that must succeed: sent again while the scanner is busy, a CHECK CONDITION is
    /// answered with REQUEST SENSE and returned as [`Error::Scanner`] (PROTOCOL.md 8.1).
    async fn checked(&mut self, cdb: &[u8], in_len: u32, out: &[u8]) -> Result<Vec<u8>, Error> {
        // E0 feeds a sheet: it gets the time of a READ
        let limit = if cdb.first() == Some(&0xE0) {
            FEED_T
        } else {
            CMD_T
        };
        for _ in 0..=RETRIES {
            let r = self.cmd(cdb, in_len, out, limit).await?;
            match r.status {
                GOOD => return Ok(r.data),
                BUSY => tokio::time::sleep(RETRY_PAUSE).await,
                CHECK_CONDITION => return Err(Error::Scanner(self.sense().await?)),
                other => {
                    return Err(Error::Protocol(format!(
                        "command {:02X}: SCSI status {other}",
                        cdb[0]
                    )));
                }
            }
        }
        Err(Error::Busy)
    }

    async fn hw_status(&mut self) -> Result<HwStatus, Error> {
        let len = proto::STATUS_LEN as u32;
        for _ in 0..=RETRIES {
            let r = self.cmd(&cdb::status(), len, &[], CMD_T).await?;
            match r.status {
                GOOD => return Ok(HwStatus(r.data)),
                BUSY => tokio::time::sleep(RETRY_PAUSE).await,
                CHECK_CONDITION => return Err(Error::Scanner(self.sense().await?)),
                other => {
                    return Err(Error::Protocol(format!("C2: SCSI status {other}")));
                }
            }
        }
        Err(Error::Busy)
    }

    /// Polls the status (`C2`), without the button bits and the host ID (see
    /// [`HwStatus::for_app`]). Fails once the scanner ended the reservation.
    pub(crate) async fn status(&mut self) -> Result<Status, Error> {
        if let Some(e) = self.ended() {
            return Err(e);
        }
        Ok(self.hw_status().await?.for_app())
    }

    /// `D6` on a usable channel; clears `job_open` only when the scanner answered.
    async fn close_job(&mut self) -> Result<(), Error> {
        let r = self.cmd(&cdb::end_job(), 0, &[], CMD_T).await?;
        if r.status == CHECK_CONDITION {
            // the end command can report a condition itself; it is asked once, never repeated
            let _ = self.sense().await;
        }
        self.job_open = false;
        Ok(())
    }

    /// Ends the session: an open job with `D6`, then the release on Port2.
    pub(crate) async fn close(mut self) -> Result<(), Error> {
        if self.job_open {
            let _ = self.close_job().await;
        }
        self.ch = None;
        match port2(
            &self.ep,
            &proto::release(self.mac),
            proto::RELEASE_REPLY_LEN,
        )
        .await?
        {
            Some(0) | None => Ok(()),
            Some(n) => Err(Error::Rejected(format!("release refused (result {n})"))),
        }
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

    /// Scans every sheet, each page to `on_page` as soon as its sheet is read. The paper path
    /// comes from `C2` before the job: the front slot gets its own `E9` and `D4` values, no paper
    /// is [`Error::FeederEmpty`] without a job (an empty job leaves the scanner in its "after the
    /// last sheet" state; ix1300-wifi `daemon.py` `run_job`).
    pub(crate) async fn scan_until(
        &mut self,
        settings: ScanSettings,
        stop: &Stop,
        on_page: &mut (dyn FnMut(Page) + Send),
    ) -> Result<(), Error> {
        if let Some(e) = self.ended() {
            return Err(e);
        }
        if self.job_open {
            self.close_job().await?; // an earlier scan future was dropped
        }
        // this scan answers the presses made before it
        self.take_button_press();
        // when C2 fails, E0 decides (ix1300-wifi daemon.py paper_path)
        let path = self
            .hw_status()
            .await
            .map_or(PaperPath::TopChute, |s| s.paper());
        if path == PaperPath::Empty {
            return Err(Error::FeederEmpty);
        }
        let presses = Some(self.triggers.presses.clone());
        let result = self
            .run_job(settings, path, stop, &mut first_forgets(presses, on_page))
            .await;
        if self.job_open {
            let _ = self.close_job().await;
        }
        if result.is_err() {
            self.take_button_press();
        }
        result
    }

    async fn run_job(
        &mut self,
        settings: ScanSettings,
        path: PaperPath,
        stop: &Stop,
        on_page: &mut (dyn FnMut(Page) + Send),
    ) -> Result<(), Error> {
        let dpi = settings.dpi;
        self.checked(&cdb::cancel_read(), 0, &[]).await?;
        self.checked(&cdb::pre_read(), 0, &proto::pre_read_block(dpi, path))
            .await?;
        let params = proto::params_block(dpi, path, settings.double_feed);
        self.checked(&cdb::params(), 0, &params).await?;
        // PROTOCOL.md 8.1 reads the status here too; only E0 decides about the paper
        let _ = self.hw_status().await;
        // no empty job either (see `scan_until`)
        if stop.asked() {
            return Err(Error::Cancelled);
        }
        // if the reply to D5 is lost the scanner may have a job: D6 ends it either way
        self.job_open = true;
        self.checked(&cdb::start_job(), 8, &[0; 8]).await?;
        let mut sheet = 0u32;
        loop {
            if sheet >= MAX_SHEETS {
                return Err(Error::Protocol(format!(
                    "more than {MAX_SHEETS} sheets in one scan; scan stopped"
                )));
            }
            if sheet == 0 && stop.asked() {
                return Err(Error::Cancelled);
            }
            // always ask for the next sheet: the scanner pulls sheets in early, so the chute
            // bit is no end test (PROTOCOL.md 8.5)
            match self.checked(&cdb::next_sheet(), 0, &[]).await {
                Ok(_) => {}
                Err(Error::Scanner(s)) if s.is_feeder_empty() => {
                    return if sheet == 0 {
                        Err(Error::FeederEmpty)
                    } else {
                        Ok(())
                    };
                }
                Err(e) => return Err(e),
            }
            stop.heard();
            stop.set_runs_out();
            let Some(front) = self.read_side(sheet, false, stop).await? else {
                // "no paper" at the first READ of a sheet: the end of the stack (8.5)
                return if sheet == 0 {
                    Err(Error::FeederEmpty)
                } else {
                    Ok(())
                };
            };
            let back = self.read_side(sheet, true, stop).await?.ok_or_else(|| {
                Error::Protocol("the back side ended without data (no paper)".into())
            })?;
            sheet += 1;
            on_page(page(Side::Front, sheet, front)?);
            if settings.duplex {
                on_page(page(Side::Back, sheet, back)?);
            }
        }
    }

    /// Reads one side of sheet `index` (0-based) and its pixel size, with the real height written
    /// into the JPEG (PROTOCOL.md 8.3, 8.4). `None` when the front's first READ says "no paper".
    async fn read_side(
        &mut self,
        index: u32,
        back: bool,
        stop: &Stop,
    ) -> Result<Option<(Vec<u8>, Option<proto::PixelSize>)>, Error> {
        let page_id = proto::page_id(index, back);
        let mut jpeg = Vec::new();
        let mut seq = 0u8;
        let mut retries = 0u32;
        let mut retry = || {
            retries += 1;
            if retries > RETRIES {
                Err(Error::Protocol(
                    "the scanner sent no image data after 100 tries".into(),
                ))
            } else {
                Ok(())
            }
        };
        loop {
            let read = cdb::read(back, page_id, seq);
            let r = self.cmd(&read, proto::READ_LEN, &[], FEED_T).await?;
            match r.status {
                BUSY => {
                    retry()?;
                    tokio::time::sleep(RETRY_PAUSE).await;
                }
                GOOD => {
                    stop.heard();
                    add(&mut jpeg, &r.data, page_id, seq)?;
                    seq = next_seq(seq)?;
                }
                CHECK_CONDITION => {
                    let sense = self.sense().await?;
                    if proto::no_data_yet(&sense) {
                        // drop the data, wait, the same READ again (PROTOCOL.md 8.3)
                        retry()?;
                        tokio::time::sleep(RETRY_PAUSE).await;
                    } else if proto::end_of_side(&sense) {
                        add(&mut jpeg, &r.data, page_id, seq)?;
                        break;
                    } else if sense.key == 0 {
                        add(&mut jpeg, &r.data, page_id, seq)?;
                        seq = next_seq(seq)?;
                    } else if sense.is_feeder_empty() && !back && seq == 0 && jpeg.is_empty() {
                        return Ok(None);
                    } else {
                        return Err(Error::Scanner(sense));
                    }
                }
                other => return Err(Error::Protocol(format!("READ: SCSI status {other}"))),
            }
        }
        let size = self.pixel_size(back, page_id).await?;
        Ok(Some((jpeg, size)))
    }

    /// The pixel size of the side just read; `None` when the scanner refuses it.
    async fn pixel_size(
        &mut self,
        back: bool,
        page_id: u8,
    ) -> Result<Option<proto::PixelSize>, Error> {
        let r = self
            .cmd(&cdb::pixel_size(back, page_id), 0x20, &[], CMD_T)
            .await?;
        if r.status == CHECK_CONDITION {
            let _ = self.sense().await?;
            return Ok(None);
        }
        Ok((r.status == GOOD)
            .then(|| proto::parse_pixel_size(&r.data))
            .flatten())
    }
}

/// The next READ sequence number of a side; it never wraps (scansnap-vens `docs/scan-rules.md`).
fn next_seq(seq: u8) -> Result<u8, Error> {
    seq.checked_add(1)
        .ok_or_else(|| Error::Protocol("too many image chunks".into()))
}

/// Appends the image bytes of a READ reply: the 2-byte prefix must name the page and the
/// sequence asked for (scansnap-vens `docs/scan-rules.md`, "While a sheet is moving"); a reply
/// without image bytes adds nothing.
fn add(jpeg: &mut Vec<u8>, data: &[u8], page: u8, seq: u8) -> Result<(), Error> {
    if data.len() < 2 {
        return Ok(());
    }
    if data[..2] != [page, seq] {
        return Err(Error::Protocol(format!(
            "unexpected chunk header {:02x?} instead of {:02x?}",
            &data[..2],
            [page, seq]
        )));
    }
    let chunk = &data[2..];
    if chunk.len() > MAX_PAGE_BYTES.saturating_sub(jpeg.len()) {
        return Err(Error::Protocol(format!(
            "page larger than {} MiB; scan stopped",
            MAX_PAGE_BYTES >> 20
        )));
    }
    jpeg.extend_from_slice(chunk);
    Ok(())
}

/// A page from a side's JPEG and pixel size: the real height goes into the JPEG's frame header,
/// which the scanner fills with the padded window length (PROTOCOL.md 8.4).
fn page(
    side: Side,
    sheet: u32,
    (mut jpeg, size): (Vec<u8>, Option<proto::PixelSize>),
) -> Result<Page, Error> {
    if let Some(s) = size.filter(|s| s.real_height > 0) {
        fix_jpeg_height(&mut jpeg, s.real_height);
    }
    let (width, height) = jpeg_size(&jpeg)
        .or_else(|| size.map(|s| (s.width, s.real_height)))
        .filter(|&(w, h)| w > 0 && h > 0)
        .ok_or_else(|| Error::Protocol("image size missing in pixel size and JPEG".into()))?;
    Ok(Page {
        side,
        sheet,
        jpeg,
        width,
        height,
    })
}

/// Checks that Lectoscan can use the iX1300 at `ep` (the setup's "pair" step; nothing is written
/// to the scanner): it must have a computer registered by ScanSnap Home, and nobody else may hold
/// it. Reserves and releases it at once.
pub async fn check(ep: Endpoint, id: &Identity) -> Result<Option<Inquiry>, Error> {
    let host_ip = crate::session::local_ip(&ep)?;
    let s = Ix1300::open(ep, id, host_ip, None).await?;
    let device = s.device.clone();
    s.close().await?;
    Ok(device)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::{FakeModel, FakeScanner};

    fn identity() -> Identity {
        Identity {
            host_id: [0x11; 8],
            host_mac: [0x02, 0, 0, 0, 0, 0x01],
            host_port: 0,
            user_id: String::new(),
            prof_id: String::new(),
        }
    }

    #[test]
    fn chunks_must_name_their_page_and_sequence() {
        let mut j = Vec::new();
        add(&mut j, &[2, 0, 0xff, 0xd8], 2, 0).unwrap();
        add(&mut j, &[2], 2, 1).unwrap();
        assert_eq!(j, [0xff, 0xd8]);
        assert!(matches!(
            add(&mut j, &[3, 1, 9], 2, 1),
            Err(Error::Protocol(_))
        ));
        assert!(matches!(
            add(&mut j, &[2, 2, 9], 2, 1),
            Err(Error::Protocol(_))
        ));
        assert!(next_seq(255).is_err());
    }

    #[tokio::test]
    async fn two_unanswered_keepalive_rounds_end_the_session() {
        let (ep, h) = FakeScanner::start_as(FakeModel::Ix1300).await;
        let timing = Timing {
            keepalive: Duration::from_millis(200),
        };
        let mut s = Ix1300::open_timed(ep, &identity(), Ipv4Addr::LOCALHOST, None, timing)
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert!(s.status().await.is_ok(), "answered rounds keep it");
        assert!(h.ix1300_keepalives() >= 2, "{}", h.ix1300_keepalives());
        h.ix1300_answer_keepalive(false);
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if matches!(s.status().await, Err(Error::Busy)) {
                break;
            }
            assert!(Instant::now() < deadline, "the session never ended");
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        s.close().await.unwrap();
    }
}
