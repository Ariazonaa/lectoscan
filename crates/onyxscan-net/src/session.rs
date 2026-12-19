//! A scanner session: connect like ScanSnap Home does, then scan.

use std::net::{Ipv4Addr, SocketAddr, UdpSocket as StdUdp};
use std::time::Duration;

use onyxscan_proto::control::{
    CMD_HELLO, CMD_JSON, CMD_NAME, CMD_REGISTER, CMD_STATE, REG_NOT_SELECTED, Registration,
    SUB_ANNOUNCE, SUB_ANNOUNCE_START, SUB_SELECT_PROFILE, SUB_USERS, announce_json, json_call,
    registration_body, registration_error, registration_ok, select_profile_json,
};
use onyxscan_proto::frame::client_frame;
use onyxscan_proto::probe::probe;
use onyxscan_proto::scsi::{
    COUNTERS_LEN, Counters, Inquiry, Sense, Side, cdb, parse_counters, parse_inquiry, parse_sense,
};
use onyxscan_proto::{ScanSettings, Status};
use tokio::net::UdpSocket;
use tokio::task::JoinHandle;

use crate::{Endpoint, Error, Identity, ScanChannel, control};

/// Limit for every control call and ordinary SCSI command.
pub(crate) const CMD_T: Duration = Duration::from_secs(5);
/// Limit for `E0` (feed) and `READ`.
const FEED_T: Duration = Duration::from_secs(20);
/// Allocation length of a `READ` chunk.
const CHUNK: u32 = 0x30_0000;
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
struct Heartbeat(JoinHandle<()>);

impl Drop for Heartbeat {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// A registered connection to the scanner.
///
/// Dropping a `Session` without [`close`](Session::close) sends no `D6`: an open scan job
/// stays unreleased on the scanner. Always call `close()`.
#[derive(Debug)]
pub struct Session {
    ep: Endpoint,
    id: Identity,
    host_ip: Ipv4Addr,
    /// `None` while a reconnect is under way or has failed.
    ch: Option<ScanChannel>,
    job_open: bool,
    /// Model and firmware from the INQUIRY answer, if the scanner gave them.
    device: Option<Inquiry>,
    _heartbeat: Heartbeat,
}

/// The local IPv4 address that routes to the scanner.
pub(crate) fn local_ip(ep: &Endpoint) -> Result<Ipv4Addr, Error> {
    let s = StdUdp::bind("0.0.0.0:0").map_err(Error::Unreachable)?;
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

/// Discovery probe (seq 0); up to 3 tries of 1 s. Failure is ignored.
async fn discover(ep: &Endpoint, mac: [u8; 6], host_ip: Ipv4Addr) {
    let Ok(sock) = UdpSocket::bind((host_ip, 0)).await else {
        return;
    };
    let pkt = probe(host_ip, mac, 0);
    let mut buf = [0u8; 512];
    for _ in 0..3 {
        if sock
            .send_to(&pkt, (ep.ip, ep.discovery_port))
            .await
            .is_err()
        {
            return;
        }
        if let Ok(Ok(_)) =
            tokio::time::timeout(Duration::from_secs(1), sock.recv_from(&mut buf)).await
        {
            return;
        }
    }
}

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

/// Initialises the scan channel; returns what the scanner named itself in the INQUIRY answer.
async fn init_channel(ch: &mut ScanChannel) -> Result<Option<Inquiry>, Error> {
    let inquiry = ch.cmd(&cdb::inquiry(), 0x60, &[], CMD_T).await?;
    ch.cmd(&cdb::e7(), 0x0C, &[], CMD_T).await?;
    ch.cmd(&cdb::vpd_f0(), 0x8B, &[], CMD_T).await?;
    ch.cmd(&cdb::status(0x30), 0x30, &[], CMD_T).await?;
    ch.cmd(&cdb::status(0x20), 0x20, &[], CMD_T).await?;
    Ok(parse_inquiry(&inquiry.data))
}

impl Session {
    /// Connects exactly like ScanSnap Home: discovery, heartbeat, announce, registration,
    /// scan channel and init. A refused or missing registration is [`Error::Busy`].
    pub async fn open(ep: Endpoint, id: Identity) -> Result<Session, Error> {
        let host_ip = local_ip(&ep)?;
        let mac = id.host_mac;
        discover(&ep, mac, host_ip).await;

        let sock = UdpSocket::bind((host_ip, 0))
            .await
            .map_err(Error::Unreachable)?;
        let pkt = probe(host_ip, mac, 1);
        let to = (ep.ip, ep.discovery_port);
        let heartbeat = Heartbeat(tokio::spawn(async move {
            loop {
                tokio::time::sleep(HEARTBEAT).await;
                let _ = sock.send_to(&pkt, to).await;
            }
        }));

        let json = announce_json(&id.user_id, host_ip, id.host_port);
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
                host_port: id.host_port,
                host_id: id.host_id,
                local_time,
                tz_bias_s,
            })
        };
        match ctl(&ep, mac, CMD_REGISTER, &register(), zero).await? {
            Some(r) if registration_ok(&r) => {}
            Some(r) if registration_error(&r) == Some(REG_NOT_SELECTED) => {
                return Err(Error::NotSelected);
            }
            _ => return Err(Error::Busy),
        }
        let mut ch = ScanChannel::connect(&ep, mac, host_ip).await?;
        let device = init_channel(&mut ch).await?;
        ctl(&ep, mac, CMD_NAME, &[], zero).await?;
        let _ = ctl(&ep, mac, CMD_REGISTER, &register(), zero).await; // failure is not fatal
        ctl(&ep, mac, CMD_JSON, &sub(SUB_ANNOUNCE, Some(&json)), zero).await?;
        ctl(&ep, mac, CMD_JSON, &sub(SUB_USERS, None), zero).await?;
        ctl(&ep, mac, CMD_STATE, &[], zero).await?;

        Ok(Session {
            ep,
            id,
            host_ip,
            ch: Some(ch),
            job_open: false,
            device,
            _heartbeat: heartbeat,
        })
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

    /// Scans every sheet in the feeder; the scanner session is always closed with `D6`. After at
    /// least one complete sheet an error comes back as [`Error::Partial`] with the finished pages.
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
        mut on_page: impl FnMut(Page) + Send,
    ) -> Result<(), Error> {
        let settings = settings.into();
        self.ensure_channel().await?; // a dropped status or wait future may have poisoned it
        if self.job_open {
            self.close_job().await?; // an earlier scan future was dropped
        }
        if trigger == Trigger::Pc {
            let body = json_call(
                SUB_SELECT_PROFILE,
                Some(&select_profile_json(&self.id.prof_id)),
            );
            let zero = [0u8; 4];
            ctl(&self.ep, self.id.host_mac, CMD_JSON, &body, zero).await?;
        }
        self.job_open = true;
        let result = self.run_job(settings, &mut on_page).await;
        let _ = self.close_job().await;
        // A failed scan reports its own error. After a good scan the pages are kept even if
        // D6 failed: `job_open` stays set and the next scan retries the release.
        result
    }

    async fn reconnect(&mut self) -> Result<(), Error> {
        // Close the old socket first: the scanner may refuse a second scan connection.
        self.ch = None;
        let mut ch = ScanChannel::connect(&self.ep, self.id.host_mac, self.host_ip).await?;
        if let Some(device) = init_channel(&mut ch).await? {
            self.device = Some(device);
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
        on_page: &mut (dyn FnMut(Page) + Send),
    ) -> Result<(), Error> {
        self.checked(&cdb::open_session(true), 8, &[0; 8]).await?;
        self.checked(&cdb::f1(), 0, &[]).await?;
        self.checked(&cdb::start(), 0, &[]).await?;
        self.checked(&cdb::set_window(), 0, &settings.window_block())
            .await?;
        self.checked(&cdb::set_mode(), 0, &settings.mode_block())
            .await?;
        self.checked(&cdb::open_session(false), 8, &[0; 8]).await?;

        let mut sheet = 0u32;
        loop {
            if sheet >= MAX_SHEETS {
                return Err(Error::Protocol(format!(
                    "more than {MAX_SHEETS} sheets in one scan; scan stopped"
                )));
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
            for page in self.read_sheet(sheet).await? {
                if settings.duplex || page.side == Side::Front {
                    on_page(page);
                }
            }
        }
    }

    /// Reads both sides of one sheet, chunk by chunk and alternating (front 0, back 0, front 1,
    /// …) as scansnack does on the iX1500; a side's image info is fetched as soon as it is done.
    async fn read_sheet(&mut self, sheet: u32) -> Result<Vec<Page>, Error> {
        let sides = [Side::Front, Side::Back];
        let mut jpeg: [Vec<u8>; 2] = [Vec::new(), Vec::new()];
        let mut chunk = [0u8; 2];
        let mut info: [Option<(u32, u32)>; 2] = [None, None];
        while info.iter().any(Option::is_none) {
            for i in 0..2 {
                if info[i].is_some() {
                    continue;
                }
                let r = self
                    .ch()?
                    .cmd(&cdb::read(sides[i], chunk[i]), CHUNK, &[], FEED_T)
                    .await?;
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
                let r = self
                    .ch()?
                    .cmd(&cdb::image_info(sides[i]), 0x20, &[], CMD_T)
                    .await?;
                if r.status != 0 {
                    return Err(Error::Scanner(self.sense().await?));
                }
                let d = r.data;
                let be = |o: usize| {
                    d.get(o..o + 4)
                        .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
                };
                match (be(8), be(12)) {
                    (Some(w), Some(h)) if w > 0 && h > 0 => {
                        info[i] = Some((w, h));
                        // At 600 dpi the JPEG header claims the maximum page height; use the
                        // real one.
                        onyxscan_proto::image::fix_jpeg_height(&mut jpeg[i], h);
                    }
                    // status 0 but no usable size: take it from the JPEG itself
                    _ => {
                        let size = onyxscan_proto::image::jpeg_size(&jpeg[i]).ok_or_else(|| {
                            Error::Protocol("image size missing in image info and JPEG".into())
                        })?;
                        info[i] = Some(size);
                    }
                }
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

#[cfg(test)]
mod tests {
    use super::{Error, add_chunk, registration_fields};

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
