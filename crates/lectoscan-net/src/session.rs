//! A scanner session: connect like ScanSnap Home does, then scan.

use std::net::{Ipv4Addr, SocketAddr, UdpSocket as StdUdp};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use lectoscan_proto::control::{
    CMD_HELLO, CMD_JSON, CMD_NAME, CMD_REGISTER, CMD_STATE, REG_NOT_SELECTED, Registration,
    SUB_ANNOUNCE, SUB_ANNOUNCE_START, SUB_SELECT_PROFILE, SUB_USERS, announce_json, device_name,
    json_call, json_call_with, registration_body, registration_error, registration_ok,
    select_profile_json,
};
use lectoscan_proto::frame::client_frame;
use lectoscan_proto::model::{Api, ButtonSignal, Connect, IX1300, IX1600, IX2500};
use lectoscan_proto::probe::{
    Dialect, Discovery, parse_discovery_reply, probe, probe_for, probe_with,
};
use lectoscan_proto::scsi::{
    COUNTERS_LEN, Counters, Inquiry, Sense, Side, cdb, parse_counters, parse_inquiry, parse_sense,
};
use lectoscan_proto::status::parse_button_notice;
use lectoscan_proto::{Model, ScanSettings, Status};
use tokio::net::UdpSocket;
use tokio::task::JoinHandle;

use crate::ix500::{Access, Ix500};
use crate::ix1300::Ix1300;
use crate::ix2500::{Ix2500, Trust};
use crate::{Endpoint, Error, Identity, ScanChannel, Stop, control};

/// Limit for every control call and ordinary SCSI command.
pub(crate) const CMD_T: Duration = Duration::from_secs(5);
/// Limit for `E0` (feed) and `READ`.
const FEED_T: Duration = Duration::from_secs(20);
/// Limit for the two `0x12` calls, whose reply is unused.
pub(crate) const QUICK_T: Duration = Duration::from_millis(300);
const HEARTBEAT: Duration = Duration::from_millis(500);
/// Limit for the page counter read (`D9`): short, as it runs right after a scan, before the
/// pages are handed on.
const COUNTERS_T: Duration = Duration::from_secs(2);
/// Sheets one scan reads at most. The feeder holds 50; a device that never reports an empty
/// feeder would otherwise fill the memory with pages.
pub const MAX_SHEETS: u32 = 1000;
/// Largest JPEG accepted for one side of a sheet (128 MiB). Far above any real page (a business
/// card at 600 dpi is about 0.3 MB); without it a device could send 256 chunks of 64 MiB each.
pub const MAX_PAGE_BYTES: usize = 128 << 20;

/// One scanned side of a sheet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    /// Front or back.
    pub side: Side,
    /// Sheet number, counting from 1.
    pub sheet: u32,
    /// The JPEG as delivered by the scanner.
    pub jpeg: Vec<u8>,
    /// Image width in pixels.
    pub width: u32,
    /// Image height in pixels.
    pub height: u32,
}

/// How a scan is started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    /// From the PC: the profile is selected first (0x0610).
    Pc,
    /// By the scanner's button: the scanner has selected its job already.
    Button,
}

/// Aborts the heartbeat task when dropped.
#[derive(Debug)]
struct Heartbeat {
    task: JoinHandle<()>,
    /// When the scanner answered last.
    answered: Arc<Mutex<Instant>>,
    /// Nobody uses the scanner: see [`sends`].
    resting: Arc<AtomicBool>,
}

/// Whether the keep-alive goes out at beat `n`: always, or at rest as ScanSnap Home does it, three
/// times and then not for some 11 s (recording of 2026-12-19).
fn sends(n: u32, resting: bool) -> bool {
    !resting || n % 24 < 3
}

impl Drop for Heartbeat {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// The port of the messages a scanner sends to every computer, such as when it is switched on.
const NOTICE_PORT: u16 = 53220;

/// Hears the messages an iX1600 sends by itself (the Scan button, somebody at its panel), so that
/// it can be left alone while nobody uses it (see [`Ssnr::take_notices`]). Its button is taken
/// from the status all the same. Stops when dropped.
#[derive(Debug)]
struct Notices {
    /// The UDP port it listens on.
    port: u16,
    heard: Arc<Mutex<Vec<u32>>>,
    tasks: Vec<JoinHandle<()>>,
}

impl Drop for Notices {
    fn drop(&mut self) {
        self.tasks.iter().for_each(JoinHandle::abort);
    }
}

impl Notices {
    /// Listens on `local:port` (port 0: any free port). `None` when the port is taken (ScanSnap
    /// Home may hold it).
    async fn start(local: Ipv4Addr, scanner: Ipv4Addr, port: u16) -> Option<Notices> {
        let own = UdpSocket::bind((local, port)).await.ok()?;
        let port = own.local_addr().ok()?.port();
        let all = UdpSocket::bind((crate::host::listen_for([scanner.into()]), NOTICE_PORT)).await;
        let heard = Arc::new(Mutex::new(Vec::new()));
        let tasks = [Some(own), all.ok()].into_iter().flatten().map(|sock| {
            let heard = heard.clone();
            tokio::spawn(async move {
                let mut buf = [0u8; 512];
                let mut last = None;
                loop {
                    let Ok((n, from)) = sock.recv_from(&mut buf).await else {
                        tokio::time::sleep(Duration::from_millis(20)).await;
                        continue;
                    };
                    if from.ip() != std::net::IpAddr::V4(scanner) {
                        continue;
                    }
                    // each comes three times
                    let notice = lectoscan_proto::status::parse_notice(&buf[..n]);
                    if notice.is_some() && notice != last {
                        last = notice;
                        let mut h = heard.lock().unwrap_or_else(|p| p.into_inner());
                        h.extend(notice.map(|(code, _)| code));
                    }
                }
            })
        });
        Some(Notices {
            port,
            tasks: tasks.collect(),
            heard,
        })
    }
}

/// Pause between closing scan channel A and opening channel B when an iX1500 session opens, and
/// the pause after it (scansnack `device.py` `Session.open`: 0.2 s and 1.0 s, marked there as not
/// tested one by one).
const IX1500_CHANNEL_GAP: Duration = Duration::from_millis(200);
const IX1500_SETTLE: Duration = Duration::from_secs(1);

/// Listens for the Scan button notices a model sends by UDP (see
/// [`lectoscan_proto::status::parse_button_notice`]); stops when dropped.
#[derive(Debug)]
struct ButtonListener {
    /// Presses not taken yet.
    pending: Arc<AtomicU32>,
    /// The UDP port it listens on.
    port: u16,
    task: JoinHandle<()>,
}

impl Drop for ButtonListener {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl ButtonListener {
    /// Listens on `local:port` (the address that reaches the scanner; port 0: any free port) for
    /// notices from `scanner`. `None` if the port is taken (ScanSnap Home may hold it): the
    /// button then only works through the status.
    async fn start(local: Ipv4Addr, scanner: Ipv4Addr, port: u16) -> Option<ButtonListener> {
        let sock = UdpSocket::bind((local, port)).await.ok()?;
        let port = sock.local_addr().ok()?.port();
        let pending = Arc::new(AtomicU32::new(0));
        let count = pending.clone();
        let task = tokio::spawn(async move {
            let mut buf = [0u8; 512];
            let mut last = None;
            loop {
                let Ok((n, from)) = sock.recv_from(&mut buf).await else {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                    continue;
                };
                if from.ip() != std::net::IpAddr::V4(scanner) {
                    continue;
                }
                // the notice comes three times per press with the same counter
                if let Some(n) = parse_button_notice(&buf[..n])
                    && last != Some(n.counter)
                {
                    last = Some(n.counter);
                    count.fetch_add(1, Ordering::SeqCst);
                }
            }
        });
        Some(ButtonListener {
            pending,
            port,
            task,
        })
    }

    /// Whether a press came in since the last call.
    fn take(&self) -> bool {
        self.pending.swap(0, Ordering::SeqCst) > 0
    }
}

/// `on_page`, forgetting the `presses` of the Scan button counted until the first page arrives:
/// the scanner can tell of the press that started the scan once more after it began.
pub(crate) fn first_forgets<'a>(
    presses: Option<Arc<AtomicU32>>,
    on_page: &'a mut (dyn FnMut(Page) + Send),
) -> impl FnMut(Page) + Send + 'a {
    let mut presses = presses;
    move |page| {
        if let Some(p) = presses.take() {
            p.store(0, Ordering::SeqCst);
        }
        on_page(page);
    }
}

/// A registered connection to an `ssNR` scanner (iX1500, iX1600) over the SCSI tunnel.
///
/// Dropping it without [`close`](Ssnr::close) sends no `D6`: an open scan job stays unreleased
/// on the scanner. Always call `close()`.
#[derive(Debug)]
pub(crate) struct Ssnr {
    ep: Endpoint,
    id: Identity,
    host_ip: Ipv4Addr,
    /// `None` while a reconnect is under way or has failed.
    ch: Option<ScanChannel>,
    job_open: bool,
    /// Model and firmware from the INQUIRY answer, if the scanner gave them.
    device: Option<Inquiry>,
    /// What differs on the wire for this scanner.
    model: &'static Model,
    /// Scan button notices by UDP (models with [`ButtonSignal::Udp`]).
    button: Option<ButtonListener>,
    /// Its other messages (models with [`ButtonSignal::Status`]).
    notices: Option<Notices>,
    heartbeat: Heartbeat,
}

/// The local IPv4 address that routes to the scanner.
pub(crate) fn local_ip(ep: &Endpoint) -> Result<Ipv4Addr, Error> {
    let s =
        StdUdp::bind((crate::host::listen_for([ep.ip.into()]), 0)).map_err(Error::Unreachable)?;
    s.connect((ep.ip, ep.discovery_port))
        .map_err(Error::Unreachable)?;
    match s.local_addr().map_err(Error::Unreachable)? {
        SocketAddr::V4(a) => Ok(*a.ip()),
        SocketAddr::V6(_) => Err(Error::Protocol("no local IPv4 address".into())),
    }
}

/// Local time for the registration and the bias in seconds (minus the UTC offset).
/// Falls back to UTC if the local offset cannot be determined.
pub(crate) fn registration_time() -> ((u16, u8, u8, u8, u8, u8), i32) {
    registration_fields(
        time::OffsetDateTime::now_local().unwrap_or_else(|_| time::OffsetDateTime::now_utc()),
    )
}

/// Local time fields and bias (minus the UTC offset in seconds) for a given moment.
fn registration_fields(now: time::OffsetDateTime) -> ((u16, u8, u8, u8, u8, u8), i32) {
    let t = (
        now.year() as u16,
        u8::from(now.month()),
        now.day(),
        now.hour(),
        now.minute(),
        now.second(),
    );
    (t, -now.offset().whole_seconds())
}

/// Discovery probes (`ssNR`, and `VENS` for the iX1300 and the iX500, iX100, iX110, which tell
/// their newer 144-byte and older 132-byte replies apart; seq 0); up to 3 tries of 1 s. Returns
/// the first reply naming a known model, else the first reply; failure is ignored.
pub(crate) async fn discover(ep: &Endpoint, mac: [u8; 6], host_ip: Ipv4Addr) -> Option<Discovery> {
    let sock = UdpSocket::bind((host_ip, 0)).await.ok()?;
    let probes = [
        probe(host_ip, mac, 0),
        probe_for(Dialect::Vens, host_ip, mac, 0),
    ];
    let mut buf = [0u8; 512];
    let mut first = None;
    for _ in 0..3 {
        for pkt in &probes {
            sock.send_to(pkt, (ep.ip, ep.discovery_port)).await.ok()?;
        }
        let until = tokio::time::Instant::now() + Duration::from_secs(1);
        while let Ok(Ok((n, _))) = tokio::time::timeout_at(until, sock.recv_from(&mut buf)).await {
            let Some(d) = parse_discovery_reply(&buf[..n]) else {
                continue;
            };
            if d.known_model().is_some() {
                return Some(d);
            }
            first.get_or_insert(d);
        }
        if first.is_some() {
            return first;
        }
    }
    None
}

/// Starts the keep-alive: `pkt` to the scanner every 0.5 s from `sock`.
fn heartbeat(sock: UdpSocket, pkt: [u8; 32], to: (Ipv4Addr, u16)) -> Heartbeat {
    let answered = Arc::new(Mutex::new(Instant::now()));
    let last = answered.clone();
    let resting = Arc::new(AtomicBool::new(false));
    let rests = resting.clone();
    let task = tokio::spawn(async move {
        let mut buf = [0u8; 512];
        let mut next = tokio::time::Instant::now() + HEARTBEAT;
        let mut beat = 0u32;
        loop {
            tokio::select! {
                () = tokio::time::sleep_until(next) => {
                    next += HEARTBEAT;
                    beat = beat.wrapping_add(1);
                    if sends(beat, rests.load(Ordering::SeqCst)) {
                        let _ = sock.send_to(&pkt, to).await;
                    }
                }
                r = sock.recv_from(&mut buf) => match r {
                    Ok((_, from)) if from.ip() == std::net::IpAddr::V4(to.0) => {
                        *last.lock().unwrap_or_else(|p| p.into_inner()) = Instant::now();
                    }
                    Ok(_) => {}
                    // Windows tells here that nobody listened
                    Err(_) => tokio::time::sleep(Duration::from_millis(20)).await,
                },
            }
        }
    });
    Heartbeat {
        task,
        answered,
        resting,
    }
}

/// The registration body (flag 0) for this host, announcing `host_port`.
fn registration(id: &Identity, host_ip: Ipv4Addr, host_port: u16) -> [u8; 352] {
    let (local_time, tz_bias_s) = registration_time();
    registration_body(&Registration {
        host_ip,
        host_port,
        host_id: id.host_id,
        local_time,
        tz_bias_s,
    })
}

/// Checks a registration reply: refused or missing is [`Error::Busy`], `fffffff9`
/// [`Error::NotSelected`].
fn check_registration(reply: Option<Vec<u8>>) -> Result<(), Error> {
    match reply {
        Some(r) if registration_ok(&r) => Ok(()),
        Some(r) if registration_error(&r) == Some(REG_NOT_SELECTED) => Err(Error::NotSelected),
        _ => Err(Error::Busy),
    }
}

/// The model of the scanner at `ep`: from its discovery reply, else `hint`, else the device name
/// of a `0x13` call (read only; the first call ScanSnap Home makes to an iX1500), else the iX1600.
async fn choose_model(
    ep: &Endpoint,
    mac: [u8; 6],
    found: Option<&Discovery>,
    hint: Option<&'static Model>,
) -> &'static Model {
    if let Some(m) = found.and_then(Discovery::known_model).or(hint) {
        return m;
    }
    if found.is_some() {
        return &IX1600; // an answer naming another model: tried like the iX1600, as before
    }
    let named = ctl(ep, mac, CMD_NAME, &[], [0; 4]).await.ok().flatten();
    if let Some(m) = named
        .as_deref()
        .and_then(device_name)
        .and_then(|n| Model::by_name(&n))
    {
        return m;
    }
    // no `ssNR` answer: an iX500, iX100 or iX110 names itself in the `VENS` dialect
    if named.is_none()
        && let Some(m) = crate::ix500::named_model(ep, mac).await
    {
        return m;
    }
    // no answer on the control port: an iX2500 refuses it but listens on HTTPS (snapctl
    // docs/protocol.md section 1)
    if named.is_none() && crate::reachable(ep.ip, ep.https_port, HTTPS_PROBE).await {
        return &IX2500;
    }
    &IX1600
}

/// The model of the scanner at `ep`, chosen as [`Session::open_with`] chooses it (discovery, then
/// `hint`, the `0x13` device name, the HTTPS port), without opening a session: for pairing,
/// which differs per model.
pub async fn model_at(
    ep: Endpoint,
    mac: [u8; 6],
    hint: Option<&'static Model>,
) -> Result<&'static Model, Error> {
    let host_ip = local_ip(&ep)?;
    let found = discover(&ep, mac, host_ip).await;
    Ok(choose_model(&ep, mac, found.as_ref(), hint).await)
}

/// How long the HTTPS port is tried when a silent scanner's model is guessed.
const HTTPS_PROBE: Duration = Duration::from_secs(2);

/// One control call; `None` means the scanner sent no reply.
pub(crate) async fn ctl(
    ep: &Endpoint,
    mac: [u8; 6],
    cmd: u32,
    body: &[u8],
    extra: [u8; 4],
) -> Result<Option<Vec<u8>>, Error> {
    ctl_within(ep, mac, cmd, body, extra, CMD_T).await
}

pub(crate) async fn ctl_within(
    ep: &Endpoint,
    mac: [u8; 6],
    cmd: u32,
    body: &[u8],
    extra: [u8; 4],
    limit: Duration,
) -> Result<Option<Vec<u8>>, Error> {
    control(ep, &client_frame(cmd, body, mac, extra), limit).await
}

/// Initialises the scan channel as ScanSnap Home does for `model`; returns what the scanner named
/// itself in the INQUIRY answer. iX1600: INQUIRY, `E7`, VPD, `C2` 0x30, `C2` 0x20. iX1500:
/// INQUIRY, VPD (0x90), `E7`, `C2` (scansnack `scsi.py` `open_session`).
async fn init_channel(ch: &mut ScanChannel, model: &Model) -> Result<Option<Inquiry>, Error> {
    let inquiry = ch.cmd(&cdb::inquiry(), 0x60, &[], CMD_T).await?;
    let vpd = cdb::vpd_f0_len(model.vpd_len);
    let vpd_len = u32::from(model.vpd_len);
    if model.vpd_first {
        ch.cmd(&vpd, vpd_len, &[], CMD_T).await?;
        ch.cmd(&cdb::e7(), 0x0C, &[], CMD_T).await?;
    } else {
        ch.cmd(&cdb::e7(), 0x0C, &[], CMD_T).await?;
        ch.cmd(&vpd, vpd_len, &[], CMD_T).await?;
    }
    ch.cmd(&cdb::status(0x30), 0x30, &[], CMD_T).await?;
    if model.second_status {
        ch.cmd(&cdb::status(0x20), 0x20, &[], CMD_T).await?;
    }
    Ok(parse_inquiry(&inquiry.data))
}

/// The model the INQUIRY answer names, when it is a known one; else `model`.
fn model_of(device: Option<&Inquiry>, model: &'static Model) -> &'static Model {
    device
        .and_then(|d| Model::by_name(&d.product))
        .unwrap_or(model)
}

impl Ssnr {
    /// Connects exactly like ScanSnap Home does with `model`: the model's sequence of announce,
    /// registration, scan channel and init.
    async fn open_model(
        ep: Endpoint,
        id: Identity,
        host_ip: Ipv4Addr,
        model: &'static Model,
    ) -> Result<Ssnr, Error> {
        match model.connect {
            Connect::Ix1600 => Self::open_ix1600(ep, id, host_ip, model).await,
            Connect::Ix1500 => Self::open_ix1500(ep, id, host_ip, model).await,
        }
    }

    /// ScanSnap Home 4.1 with the iX1600: heartbeat, `0x0410`, `0x12` twice, `0x11`, scan
    /// channel and init, `0x13`, `0x11`, `0x0210`, `0x0100`, `0x30`.
    async fn open_ix1600(
        ep: Endpoint,
        id: Identity,
        host_ip: Ipv4Addr,
        model: &'static Model,
    ) -> Result<Ssnr, Error> {
        let mac = id.host_mac;
        let sock = UdpSocket::bind((host_ip, 0))
            .await
            .map_err(Error::Unreachable)?;
        let heartbeat = heartbeat(sock, probe(host_ip, mac, 1), (ep.ip, ep.discovery_port));

        let notices = match model.button {
            ButtonSignal::Udp => None,
            ButtonSignal::Status => Notices::start(host_ip, ep.ip, id.host_port).await,
        };
        let host_port = notices.as_ref().map_or(id.host_port, |n| n.port);
        let json = announce_json(&id.user_id, host_ip, host_port);
        let sub = |s: u16, j: Option<&str>| json_call(s, j);
        let zero = [0u8; 4];
        ctl(
            &ep,
            mac,
            CMD_JSON,
            &sub(SUB_ANNOUNCE_START, Some(&json)),
            zero,
        )
        .await?;
        for _ in 0..2 {
            ctl_within(&ep, mac, CMD_HELLO, &[], [0, 0, 0, 1], QUICK_T).await?;
        }
        let register = || {
            let (local_time, tz_bias_s) = registration_time();
            registration_body(&Registration {
                host_ip,
                host_port,
                host_id: id.host_id,
                local_time,
                tz_bias_s,
            })
        };
        check_registration(ctl(&ep, mac, CMD_REGISTER, &register(), zero).await?)?;
        let mut ch = ScanChannel::connect(&ep, mac, host_ip).await?;
        let device = init_channel(&mut ch, model).await?;
        ctl(&ep, mac, CMD_NAME, &[], zero).await?;
        let _ = ctl(&ep, mac, CMD_REGISTER, &register(), zero).await; // failure is not fatal
        ctl(&ep, mac, CMD_JSON, &sub(SUB_ANNOUNCE, Some(&json)), zero).await?;
        ctl(&ep, mac, CMD_JSON, &sub(SUB_USERS, None), zero).await?;
        ctl(&ep, mac, CMD_STATE, &[], zero).await?;

        // the INQUIRY answer has the last word on what is scanned with
        let model = model_of(device.as_ref(), model);
        let button = match model.button {
            ButtonSignal::Udp => ButtonListener::start(host_ip, ep.ip, id.host_port).await,
            ButtonSignal::Status => None,
        };
        Ok(Ssnr {
            ep,
            id,
            host_ip,
            ch: Some(ch),
            job_open: false,
            device,
            model,
            button,
            notices,
            heartbeat,
        })
    }

    /// ScanSnap Home with the iX1500 (scansnack `docs/protocol-ix1500.md`, "App start / connect";
    /// `device.py` `Session.open`, `control.py` `Control.connect`): scan channel A with INQUIRY,
    /// VPD, `E7`, `C2`; `0x13`, `0x0100`, `0x0210`, `0x11` flag 0; A closed, a new channel B with
    /// `C2`; then the keep-alive (seq 1, flag `0x1000`, its own port). The Scan button listener
    /// binds the identity's host port first: that port is announced and registered.
    async fn open_ix1500(
        ep: Endpoint,
        id: Identity,
        host_ip: Ipv4Addr,
        model: &'static Model,
    ) -> Result<Ssnr, Error> {
        let mac = id.host_mac;
        let zero = [0u8; 4];
        let len = model.json_length;
        let button = ButtonListener::start(host_ip, ep.ip, id.host_port).await;
        let host_port = button.as_ref().map_or(id.host_port, |b| b.port);

        let mut a = ScanChannel::connect(&ep, mac, host_ip).await?;
        let device = init_channel(&mut a, model).await?;
        ctl(&ep, mac, CMD_NAME, &[], zero).await?;
        ctl(
            &ep,
            mac,
            CMD_JSON,
            &json_call_with(SUB_USERS, None, len),
            zero,
        )
        .await?;
        let json = announce_json(&id.user_id, host_ip, host_port);
        let announce = json_call_with(SUB_ANNOUNCE, Some(&json), len);
        ctl(&ep, mac, CMD_JSON, &announce, zero).await?;
        let reply = ctl(
            &ep,
            mac,
            CMD_REGISTER,
            &registration(&id, host_ip, host_port),
            zero,
        )
        .await?;
        check_registration(reply)?;
        drop(a);
        tokio::time::sleep(IX1500_CHANNEL_GAP).await;
        let mut ch = ScanChannel::connect(&ep, mac, host_ip).await?;
        ch.cmd(&cdb::status(0x30), 0x30, &[], CMD_T).await?;

        let sock = UdpSocket::bind((host_ip, 0))
            .await
            .map_err(Error::Unreachable)?;
        let port = sock.local_addr().map_err(Error::Unreachable)?.port();
        let pkt = probe_with(host_ip, mac, 1, port, model.heartbeat_flag);
        let heartbeat = heartbeat(sock, pkt, (ep.ip, ep.discovery_port));
        tokio::time::sleep(IX1500_SETTLE).await;

        let model = model_of(device.as_ref(), model);
        Ok(Ssnr {
            ep,
            id,
            host_ip,
            ch: Some(ch),
            job_open: false,
            device,
            model,
            button,
            notices: None,
            heartbeat,
        })
    }

    /// What differs on the wire for this scanner (iX1600, iX1500).
    pub fn model(&self) -> &'static Model {
        self.model
    }

    /// Whether the scanner sent a Scan button notice by UDP since the last call (models with
    /// [`ButtonSignal::Udp`]; always `false` for the others, whose button is in the
    /// [`status`](Self::status)). A scan answers every press made before its first page; later
    /// ones count, unless it fails.
    pub fn take_button_press(&self) -> bool {
        self.button.as_ref().is_some_and(ButtonListener::take)
    }

    /// Whether Scan button notices by UDP are listened for (the port was free).
    pub fn listens_for_button(&self) -> bool {
        self.button.is_some()
    }

    /// What the scanner told by itself since the last call (the codes of its messages); `None`
    /// when its messages cannot be heard. The status then has to be asked for all the time.
    pub fn take_notices(&self) -> Option<Vec<u32>> {
        let n = self.notices.as_ref()?;
        Some(std::mem::take(
            &mut *n.heard.lock().unwrap_or_else(|p| p.into_inner()),
        ))
    }

    /// The keep-alive goes out less often while nobody uses the scanner.
    pub fn rest(&self, on: bool) {
        self.heartbeat.resting.store(on, Ordering::SeqCst);
    }

    /// How long the scanner has not answered the keep-alive.
    pub fn silent_for(&self) -> Duration {
        let last = &self.heartbeat.answered;
        last.lock().unwrap_or_else(|p| p.into_inner()).elapsed()
    }

    /// Ends the session: releases an open scan job with `D6` (on a fresh channel if the
    /// old one is unusable), then drops the connection.
    pub async fn close(mut self) -> Result<(), Error> {
        if self.job_open {
            self.close_job().await?;
        }
        Ok(())
    }

    /// Model and firmware as the scanner named them when the scan channel was set up.
    pub fn device(&self) -> Option<&Inquiry> {
        self.device.as_ref()
    }

    /// Polls the scanner's status (C2).
    pub async fn status(&mut self) -> Result<Status, Error> {
        self.ensure_channel().await?;
        let r = self.ch()?.cmd(&cdb::status(0x30), 0x30, &[], CMD_T).await?;
        Ok(Status(r.data))
    }

    /// Reads the page counters (`D9`, 32 bytes). Never during a scan: a scan job left open by a
    /// dropped scan is released first. A reply too short for the three counters is an
    /// [`Error::Protocol`].
    pub async fn read_counters(&mut self) -> Result<Counters, Error> {
        if !self.model.counters {
            return Err(Error::Protocol(format!(
                "page counters: not known how to read them on the {}",
                self.model.name
            )));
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

    /// Closes a job a dropped scan left open (see [`Session::release`]).
    pub async fn release(&mut self) -> Result<(), Error> {
        if self.job_open {
            self.close_job().await?;
            // pressed during that scan, not for the next one
            self.take_button_press();
        }
        Ok(())
    }

    /// Hands each page to `on_page` as soon as its sheet is read, while the scanner feeds the
    /// next one (see [`Session::scan_until`]).
    pub async fn scan_until(
        &mut self,
        settings: ScanSettings,
        trigger: Trigger,
        stop: &Stop,
        on_page: &mut (dyn FnMut(Page) + Send),
    ) -> Result<(), Error> {
        self.ensure_channel().await?; // a dropped status or wait future may have poisoned it
        if self.job_open {
            self.close_job().await?; // an earlier scan future was dropped
        }
        let zero = [0u8; 4];
        let len = self.model.json_length;
        if self.model.select_every_scan {
            // iX1500: 0x0100 right before 0x0610, for button scans too (scansnack device.py
            // Device._scan; without 0x0610 D5 fails with 3/80/33)
            let users = json_call_with(SUB_USERS, None, len);
            ctl(&self.ep, self.id.host_mac, CMD_JSON, &users, zero).await?;
        }
        if trigger == Trigger::Pc || self.model.select_every_scan {
            let body = json_call_with(
                SUB_SELECT_PROFILE,
                Some(&select_profile_json(&self.id.prof_id)),
                len,
            );
            ctl(&self.ep, self.id.host_mac, CMD_JSON, &body, zero).await?;
        }
        // this scan answers the presses made before it
        self.take_button_press();
        self.job_open = true;
        let presses = self.button.as_ref().map(|b| b.pending.clone());
        let result = self
            .run_job(settings, stop, &mut first_forgets(presses, on_page))
            .await;
        let _ = self.close_job().await;
        if result.is_err() {
            self.take_button_press();
        }
        // A failed scan reports its own error. After a good scan the pages are kept even if
        // D6 failed: `job_open` stays set and the next scan retries the release.
        result
    }

    async fn reconnect(&mut self) -> Result<(), Error> {
        // Close the old socket first: the scanner may refuse a second scan connection.
        self.ch = None;
        let mut ch = ScanChannel::connect(&self.ep, self.id.host_mac, self.host_ip).await?;
        match self.model.connect {
            Connect::Ix1600 => {
                if let Some(device) = init_channel(&mut ch, self.model).await? {
                    self.device = Some(device);
                }
            }
            // like channel B when the session opened: status only (scansnack device.py)
            Connect::Ix1500 => {
                ch.cmd(&cdb::status(0x30), 0x30, &[], CMD_T).await?;
            }
        }
        self.ch = Some(ch);
        Ok(())
    }

    /// The scan channel; only usable after [`ensure_channel`](Self::ensure_channel).
    fn ch(&mut self) -> Result<&mut ScanChannel, Error> {
        self.ch
            .as_mut()
            .ok_or_else(|| Error::Protocol("channel not connected".into()))
    }

    async fn ensure_channel(&mut self) -> Result<(), Error> {
        if self.ch.as_ref().is_none_or(ScanChannel::is_poisoned) {
            self.reconnect().await?;
        }
        Ok(())
    }

    /// `D6` on a usable channel; clears `job_open` only when the scanner answered.
    async fn close_job(&mut self) -> Result<(), Error> {
        self.ensure_channel().await?;
        self.ch()?.cmd(&cdb::release(), 0, &[], CMD_T).await?;
        self.job_open = false;
        Ok(())
    }

    async fn sense(&mut self) -> Result<Sense, Error> {
        let r = self
            .ch()?
            .cmd(&cdb::request_sense(), 18, &[], CMD_T)
            .await?;
        parse_sense(&r.data).ok_or_else(|| Error::Protocol("sense data unreadable".into()))
    }

    /// A setup command that must succeed.
    async fn checked(&mut self, cdb: &[u8], in_len: u32, out: &[u8]) -> Result<(), Error> {
        let r = self.ch()?.cmd(cdb, in_len, out, CMD_T).await?;
        if r.status != 0 {
            return Err(Error::Scanner(self.sense().await?));
        }
        Ok(())
    }

    /// Feeds and reads sheet after sheet, each page to `on_page` once its sheet is complete.
    async fn run_job(
        &mut self,
        settings: ScanSettings,
        stop: &Stop,
        on_page: &mut (dyn FnMut(Page) + Send),
    ) -> Result<(), Error> {
        let model = self.model;
        self.checked(&cdb::open_session(true), 8, &[0; 8]).await?;
        if model.has_f1 {
            self.checked(&cdb::f1(), 0, &[]).await?;
        }
        self.checked(&cdb::start(), 0, &[]).await?;
        self.checked(&cdb::set_window(), 0, &settings.window_block_for(model))
            .await?;
        self.checked(&cdb::set_mode(), 0, &settings.mode_block_for(model))
            .await?;
        if model.second_open {
            self.checked(&cdb::open_session(false), 8, &[0; 8]).await?;
        }
        if model.sense_after_mode {
            // iX1500: one REQUEST SENSE before the first feed, as ScanSnap Home (scansnack
            // scanner.py Scanner.scan); its answer is not needed
            self.ch()?
                .cmd(&cdb::request_sense(), 18, &[], CMD_T)
                .await?;
        }
        let read_len = settings.read_len_for(model);

        let mut sheet = 0u32;
        loop {
            if sheet >= MAX_SHEETS {
                return Err(Error::Protocol(format!(
                    "more than {MAX_SHEETS} sheets in one scan; scan stopped"
                )));
            }
            // looked at only here: an iX1600 shows the press of its button until a job ran, so a
            // scan stopped before its first sheet runs an empty one
            if sheet == 0 && stop.asked() {
                return Err(Error::Cancelled);
            }
            let r = self.ch()?.cmd(&cdb::feed(), 0, &[], FEED_T).await?;
            if r.status != 0 {
                let sense = self.sense().await?;
                return match (sense.is_feeder_empty(), sheet) {
                    (true, 0) => Err(Error::FeederEmpty),
                    (true, _) => Ok(()),
                    _ => Err(Error::Scanner(sense)),
                };
            }
            sheet += 1;
            stop.heard();
            stop.set_runs_out();
            for page in self.read_sheet(sheet, read_len, stop).await? {
                if settings.duplex || page.side == Side::Front {
                    on_page(page);
                }
            }
            if settings.double_feed && model.status_after_sheet {
                self.overlap_check().await?;
            }
        }
    }

    /// After a sheet, as ScanSnap Home on the iX1600: the status (`C2`, 0x20 bytes). An overlap
    /// shows there only (byte 6 bit 0, error code in byte 7; sense and image info are as for any
    /// sheet). Then ScanSnap Home sends `EE` with the error code and asks the user how to go on;
    /// Lectoscan sends the same `EE` and stops, the sheet's pages already handed out.
    async fn overlap_check(&mut self) -> Result<(), Error> {
        let r = self.ch()?.cmd(&cdb::status(0x20), 0x20, &[], CMD_T).await?;
        let st = Status(r.data);
        if !st.double_feed() {
            return Ok(());
        }
        let code = st.error_code();
        // its answer changes nothing: the scan stops either way, and D6 follows
        let _ = self
            .ch()?
            .cmd(
                &cdb::acknowledge_error(),
                0,
                &lectoscan_proto::scsi::acknowledge_block(code),
                CMD_T,
            )
            .await;
        Err(Error::Overlap { code })
    }

    /// Reads both sides of one sheet, chunk by chunk and alternating (front 0, back 0, front 1,
    /// …) as scansnack does on the iX1500, `read_len` bytes at most per chunk. The image info
    /// (the real size) is read for each side as soon as it is done (iX1600), or once per sheet
    /// for the side that ended last and taken for both (iX1500, scansnack `scanner.py`).
    async fn read_sheet(
        &mut self,
        sheet: u32,
        read_len: u32,
        stop: &Stop,
    ) -> Result<Vec<Page>, Error> {
        let sides = [Side::Front, Side::Back];
        let per_side = self.model.info_per_side;
        let mut jpeg: [Vec<u8>; 2] = [Vec::new(), Vec::new()];
        let mut chunk = [0u8; 2];
        let mut done = [false; 2];
        let mut info: [Option<(u32, u32)>; 2] = [None, None];
        let mut last = 0;
        while done.iter().any(|d| !d) {
            for i in 0..2 {
                if done[i] {
                    continue;
                }
                let read = cdb::read_len(sides[i], chunk[i], read_len);
                let r = self.ch()?.cmd(&read, read_len, &[], FEED_T).await?;
                if r.status != 0 && r.data.len() < 2 {
                    // a READ refused without image data (a double feed, a jam): the sense says
                    // why, not the missing chunk header
                    let sense = self.sense().await?;
                    if !sense.eom {
                        return Err(Error::Scanner(sense));
                    }
                }
                let want = [u8::from(i == 1), chunk[i]];
                if r.data.get(..2) != Some(&want[..]) {
                    return Err(Error::Protocol(format!(
                        "unexpected chunk header {:02x?} instead of {want:02x?}",
                        r.data.get(..2).unwrap_or_default()
                    )));
                }
                stop.heard();
                add_chunk(&mut jpeg[i], &r.data[2..], MAX_PAGE_BYTES)?;
                chunk[i] = chunk[i]
                    .checked_add(1)
                    .ok_or_else(|| Error::Protocol("too many image chunks".into()))?;
                if r.status == 0 {
                    continue;
                }
                let sense = self.sense().await?;
                if !sense.eom {
                    return Err(Error::Scanner(sense));
                }
                done[i] = true;
                last = i;
                if per_side {
                    let size = self.image_size(&cdb::image_info(sides[i])).await?;
                    info[i] = Some(page_size(&mut jpeg[i], size)?);
                }
            }
        }
        if !per_side {
            let size = self.image_size(&cdb::image_info_of(sides[last])).await?;
            for i in 0..2 {
                info[i] = Some(page_size(&mut jpeg[i], size)?);
            }
        }
        Ok(sides
            .into_iter()
            .zip(jpeg)
            .zip(info)
            .map(|((side, jpeg), info)| {
                let (width, height) = info.unwrap_or_default();
                Page {
                    side,
                    sheet,
                    jpeg,
                    width,
                    height,
                }
            })
            .collect())
    }

    /// Reads an image info block: width and height when both are usable, `None` when the
    /// scanner answered without them; a refusal is an error.
    async fn image_size(&mut self, info: &[u8]) -> Result<Option<(u32, u32)>, Error> {
        let r = self.ch()?.cmd(info, 0x20, &[], CMD_T).await?;
        if r.status != 0 {
            return Err(Error::Scanner(self.sense().await?));
        }
        let d = r.data;
        let be = |o: usize| {
            d.get(o..o + 4)
                .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
        };
        Ok(match (be(8), be(12)) {
            (Some(w), Some(h)) if w > 0 && h > 0 => Some((w, h)),
            _ => None,
        })
    }
}

/// A page's size from its image info, fixing the JPEG header's height to it (at 600 dpi the
/// iX1600 claims the maximum page height there); without usable info, the JPEG's own size.
fn page_size(jpeg: &mut [u8], info: Option<(u32, u32)>) -> Result<(u32, u32), Error> {
    match info {
        Some((w, h)) => {
            lectoscan_proto::image::fix_jpeg_height(jpeg, h);
            Ok((w, h))
        }
        // status 0 but no usable size: take it from the JPEG itself
        None => lectoscan_proto::image::jpeg_size(jpeg)
            .ok_or_else(|| Error::Protocol("image size missing in image info and JPEG".into())),
    }
}

/// Appends one READ chunk to a side's JPEG, refusing a JPEG of more than `limit` bytes.
fn add_chunk(jpeg: &mut Vec<u8>, chunk: &[u8], limit: usize) -> Result<(), Error> {
    if chunk.len() > limit.saturating_sub(jpeg.len()) {
        return Err(Error::Protocol(format!(
            "page larger than {} MiB; scan stopped",
            limit >> 20
        )));
    }
    jpeg.extend_from_slice(chunk);
    Ok(())
}

/// A connection to the scanner: the `ssNR` tunnel of the iX1500 and iX1600, or the HTTPS API of
/// the iX2500 (see [`crate::ix2500`]), or the newer `VENS` layout of the iX1300 (see
/// [`crate::ix1300`]).
///
/// Dropping a `Session` without [`close`](Session::close) leaves the scanner's job or session to
/// time out on its own. Always call `close()`.
#[derive(Debug)]
pub struct Session {
    inner: Inner,
}

#[derive(Debug)]
enum Inner {
    Ssnr(Box<Ssnr>),
    Ix2500(Box<Ix2500>),
    Ix500(Box<Ix500>),
    Ix1300(Box<Ix1300>),
}

impl Session {
    /// Connects exactly like ScanSnap Home does with this model (see [`open_as`](Self::open_as)).
    pub async fn open(ep: Endpoint, id: Identity) -> Result<Session, Error> {
        Self::open_with(ep, id, None, &Trust::none()).await
    }

    /// [`open_with`](Self::open_with) without known iX2500 scanners.
    pub async fn open_as(
        ep: Endpoint,
        id: Identity,
        hint: Option<&'static Model>,
    ) -> Result<Session, Error> {
        Self::open_with(ep, id, hint, &Trust::none()).await
    }

    /// Connects to the scanner at `ep` as its model asks. The model comes from the discovery
    /// reply; a scanner that does not answer it (it stays silent for a while after a session) is
    /// taken to be `hint` (e.g. the model seen last), else the model its `0x13` device name
    /// names, else an iX2500 when only its HTTPS port answers, else an iX1600.
    ///
    /// iX1500, iX1600: exactly like ScanSnap Home, announce, registration, scan channel and init;
    /// a refused or missing registration is [`Error::Busy`]. iX2500: its key is checked against
    /// `trust` and the session opened with the approval stored there; an iX2500 not paired yet
    /// is [`Error::NotPaired`], a changed key [`Error::CertificateChanged`]. iX1300: reserved with
    /// the host ID it has registered; none is [`Error::NoHostId`], another holder [`Error::Busy`].
    pub async fn open_with(
        ep: Endpoint,
        id: Identity,
        hint: Option<&'static Model>,
        trust: &Trust,
    ) -> Result<Session, Error> {
        Self::open_full(ep, id, hint, trust, &Access::none()).await
    }

    /// [`open_with`](Self::open_with), with what an iX500, iX100 or iX110 needs: the Wi-Fi
    /// password the user entered and where the host IDs that worked are kept (see
    /// [`crate::ix500`]). A refused password is [`Error::Password`], a scanner that knows no
    /// host ID of ours [`Error::HostNotRegistered`].
    pub async fn open_full(
        ep: Endpoint,
        id: Identity,
        hint: Option<&'static Model>,
        trust: &Trust,
        access: &Access,
    ) -> Result<Session, Error> {
        let host_ip = local_ip(&ep)?;
        let mac = id.host_mac;
        let found = discover(&ep, mac, host_ip).await;
        let model = choose_model(&ep, mac, found.as_ref(), hint).await;
        let inner = match model.api {
            Api::Ssnr => Inner::Ssnr(Box::new(Ssnr::open_model(ep, id, host_ip, model).await?)),
            Api::Https => {
                let serial = found.as_ref().and_then(Discovery::serial);
                Inner::Ix2500(Box::new(Ix2500::open(ep, &id, trust, serial).await?))
            }
            Api::VensOld => {
                let found = found.as_ref().filter(|d| d.known_model().is_some());
                Inner::Ix500(Box::new(
                    Ix500::open(ep, &id, host_ip, model, found, access).await?,
                ))
            }
            Api::VensNew => Inner::Ix1300(Box::new(
                Ix1300::open(ep, &id, host_ip, found.as_ref()).await?,
            )),
            Api::Usb | Api::Other => {
                return Err(Error::NotSupported {
                    model: model.name,
                    what: "a session over the network",
                });
            }
        };
        Ok(Session { inner })
    }

    /// The fields an iX2500 answered with when none of them was its firmware version, for the log.
    pub fn unnamed_firmware(&self) -> Option<&str> {
        match &self.inner {
            Inner::Ix2500(s) => s.unnamed(),
            _ => None,
        }
    }

    /// How an iX500, iX100 or iX110 was registered, one line for the log (`None` for the other
    /// models).
    pub fn registration_note(&self) -> Option<String> {
        match &self.inner {
            Inner::Ix500(s) => Some(format!(
                "{}; power-on notice {}",
                s.registered().describe(),
                if s.listens_for_power_on() {
                    "listened for"
                } else {
                    "port taken"
                }
            )),
            _ => None,
        }
    }

    /// What differs on the wire for this scanner (iX1600, iX1500, iX2500).
    /// What differs on the wire for this scanner (iX1600, iX1500, iX2500, iX1300, iX500,
    /// iX100, iX110).
    pub fn model(&self) -> &'static Model {
        match &self.inner {
            Inner::Ssnr(s) => s.model(),
            Inner::Ix2500(_) => &IX2500,
            Inner::Ix500(s) => s.model(),
            Inner::Ix1300(_) => &IX1300,
        }
    }

    /// Whether the scanner sent a Scan button notice by UDP since the last call (models with
    /// [`ButtonSignal::Udp`]; always `false` for the others, whose button is in the
    /// [`status`](Self::status)). A scan answers every press made before its first page; later
    /// ones count, unless it fails.
    pub fn take_button_press(&self) -> bool {
        match &self.inner {
            Inner::Ssnr(s) => s.take_button_press(),
            Inner::Ix2500(_) => false,
            Inner::Ix500(s) => s.take_button_press(),
            Inner::Ix1300(s) => s.take_button_press(),
        }
    }

    /// What an iX1600 told by itself since the last call, `None` when that cannot be heard or is
    /// another model.
    pub fn take_notices(&self) -> Option<Vec<u32>> {
        match &self.inner {
            Inner::Ssnr(s) => s.take_notices(),
            _ => None,
        }
    }

    /// The keep-alive goes out less often while nobody uses the scanner (iX1600 and iX1500).
    pub fn rest(&self, on: bool) {
        if let Inner::Ssnr(s) = &self.inner {
            s.rest(on);
        }
    }

    /// How long the scanner has not answered the keep-alive (iX1600 and iX1500; else zero).
    pub fn silent_for(&self) -> Duration {
        match &self.inner {
            Inner::Ssnr(s) => s.silent_for(),
            _ => Duration::ZERO,
        }
    }

    /// Whether Scan button notices by UDP are listened for (the port was free).
    pub fn listens_for_button(&self) -> bool {
        match &self.inner {
            Inner::Ssnr(s) => s.listens_for_button(),
            Inner::Ix2500(_) => false,
            Inner::Ix500(s) => s.listens_for_button(),
            Inner::Ix1300(_) => true,
        }
    }

    /// Ends the session: releases an open scan job with `D6` (on a fresh channel if the old one
    /// is unusable), then drops the connection; on the iX2500 the API session is deleted.
    pub async fn close(self) -> Result<(), Error> {
        match self.inner {
            Inner::Ssnr(s) => s.close().await,
            Inner::Ix2500(s) => s.close().await,
            Inner::Ix500(s) => s.close().await,
            Inner::Ix1300(s) => s.close().await,
        }
    }

    /// Model and firmware as the scanner named them when the session opened.
    pub fn device(&self) -> Option<&Inquiry> {
        match &self.inner {
            Inner::Ssnr(s) => s.device(),
            Inner::Ix2500(s) => Some(s.device()),
            Inner::Ix500(s) => s.device(),
            Inner::Ix1300(s) => s.device(),
        }
    }

    /// Polls the scanner's status (C2; on the iX2500 the hardware status in the same layout,
    /// see [`crate::ix2500`]).
    pub async fn status(&mut self) -> Result<Status, Error> {
        match &mut self.inner {
            Inner::Ssnr(s) => s.status().await,
            Inner::Ix2500(s) => s.status().await,
            Inner::Ix500(s) => s.status().await,
            Inner::Ix1300(s) => s.status().await,
        }
    }

    /// Reads the page counters (`D9`, 32 bytes). Never during a scan: a scan job left open by a
    /// dropped scan is released first. A reply too short for the three counters is an
    /// [`Error::Protocol`]; models without known counters give an error at once.
    pub async fn read_counters(&mut self) -> Result<Counters, Error> {
        match &mut self.inner {
            Inner::Ssnr(s) => s.read_counters().await,
            Inner::Ix2500(s) => Err(s.read_counters()),
            Inner::Ix500(s) => s.read_counters().await,
            Inner::Ix1300(s) => Err(s.read_counters()),
        }
    }

    /// Scans every sheet in the feeder; the scanner's job is always closed. After at least one
    /// complete sheet an error comes back as [`Error::Partial`] with the finished pages.
    pub async fn scan(
        &mut self,
        settings: impl Into<ScanSettings>,
        trigger: Trigger,
    ) -> Result<Vec<Page>, Error> {
        let mut pages = Vec::new();
        match self.scan_each(settings, trigger, |p| pages.push(p)).await {
            Ok(()) => Ok(pages),
            Err(cause) if pages.is_empty() => Err(cause),
            Err(cause) => Err(Error::Partial {
                pages,
                cause: Box::new(cause),
            }),
        }
    }

    /// Like [`scan`](Self::scan), but hands each page to `on_page` as soon as its sheet is read,
    /// while the scanner feeds the next one. An error after some pages is returned as it is (not
    /// as [`Error::Partial`]): the pages are with the caller already.
    pub async fn scan_each(
        &mut self,
        settings: impl Into<ScanSettings>,
        trigger: Trigger,
        on_page: impl FnMut(Page) + Send,
    ) -> Result<(), Error> {
        self.scan_until(settings, trigger, &Stop::default(), on_page)
            .await
    }

    /// Like [`scan_each`](Self::scan_each), until `stop` is asked for: the sheet being read is
    /// finished, no other one is fed, the scanner's job is closed, and the scan ends with
    /// [`Error::Cancelled`]. When this future is dropped instead, [`release`](Self::release)
    /// closes the job.
    pub async fn scan_until(
        &mut self,
        settings: impl Into<ScanSettings>,
        trigger: Trigger,
        stop: &Stop,
        mut on_page: impl FnMut(Page) + Send,
    ) -> Result<(), Error> {
        let settings = settings.into();
        match &mut self.inner {
            Inner::Ssnr(s) => s.scan_until(settings, trigger, stop, &mut on_page).await,
            // a PC scan and a button scan run the same job (snapctl docs/protocol.md 13.1)
            Inner::Ix2500(s) => s.scan_until(settings, stop, &mut on_page).await,
            // no profile to select: a PC scan and a button scan run the same job
            Inner::Ix500(s) => s.scan_until(settings, stop, &mut on_page).await,
            // the button only tells the PC to start: both run the same job (PROTOCOL.md 6)
            Inner::Ix1300(s) => s.scan_until(settings, stop, &mut on_page).await,
        }
    }

    /// Closes the scanner's job if a scan whose future was dropped left it open.
    pub async fn release(&mut self) -> Result<(), Error> {
        match &mut self.inner {
            Inner::Ssnr(s) => s.release().await,
            Inner::Ix2500(s) => s.release().await,
            Inner::Ix500(s) => s.release().await,
            Inner::Ix1300(s) => s.release().await,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Error, add_chunk, registration_fields, sends};

    #[test]
    fn at_rest_the_keep_alive_goes_out_three_times_and_then_pauses() {
        let sent = |resting| (0..48).filter(|n| sends(*n, resting)).collect::<Vec<u32>>();
        assert_eq!(sent(true), [0, 1, 2, 24, 25, 26]);
        assert_eq!(sent(false).len(), 48);
    }

    #[test]
    fn a_page_stops_growing_at_the_limit() {
        let mut j = Vec::new();
        add_chunk(&mut j, &[1; 6], 10).unwrap();
        add_chunk(&mut j, &[2; 4], 10).unwrap();
        assert_eq!(j.len(), 10, "exactly the limit is fine");
        assert!(matches!(
            add_chunk(&mut j, &[3], 10),
            Err(Error::Protocol(_))
        ));
        assert_eq!(j.len(), 10, "the refused chunk is not kept");
    }
    use time::{Date, Month, PrimitiveDateTime, Time, UtcOffset};

    fn at(offset_h: i8) -> time::OffsetDateTime {
        PrimitiveDateTime::new(
            Date::from_calendar_date(2026, Month::December, 12).unwrap(),
            Time::from_hms(22, 0, 5).unwrap(),
        )
        .assume_offset(UtcOffset::from_hms(offset_h, 0, 0).unwrap())
    }

    #[test]
    fn bias_is_minus_the_utc_offset() {
        // capture in CET: bias -3600
        assert_eq!(
            registration_fields(at(1)),
            ((2026, 12, 12, 22, 0, 5), -3600)
        );
        assert_eq!(registration_fields(at(2)).1, -7200);
        assert_eq!(registration_fields(at(-5)).1, 18000);
        assert_eq!(registration_fields(at(0)).1, 0);
    }
}
