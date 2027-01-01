//! The scan itself: settings, then sheet after sheet.

use std::io::Cursor;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use image::ExtendedColorType;
use image::codecs::jpeg::{JpegEncoder, PixelDensity};
use lectoscan_net::{Error, Inquiry, MAX_SHEETS, Page, ScanSettings, Step, Stop};
use lectoscan_proto::classic::{
    self, Area, CAPABILITIES_LEN, Capabilities, ColorOrder, UsbModel, cdb, parse_capabilities,
};
use lectoscan_proto::scsi::{Sense, Side, parse_inquiry};
use lectoscan_proto::usb_panel::{self, Subject};
use lectoscan_proto::users::{SelectedProfile, parse_selected_profile};
use serde_json::Value;

use crate::wire::{Pipe, Reply, Status, Wire};
use crate::{Found, UsbPipe};

/// Image bytes asked for at once, at most.
const CHUNK: usize = 256 << 10;
/// JPEG quality of a page: high, as profiles compress again later.
const QUALITY: u8 = 95;

/// How long the scanner may take, and how often it is asked.
#[derive(Debug, Clone, Copy)]
struct Patience {
    /// Between two questions.
    poll: Duration,
    /// Without any progress.
    limit: Duration,
}

impl Patience {
    const DEFAULT: Patience = Patience {
        poll: Duration::from_millis(200),
        limit: Duration::from_secs(30),
    };
    /// For a scanner that does not feed yet, just opened or woken up.
    const WAKING: Patience = Patience {
        poll: Duration::from_millis(500),
        limit: Duration::from_secs(10),
    };
}

/// Why a scan ended without an error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    /// All sheets are read.
    FeederEmpty,
    /// The caller stopped it.
    Cancelled,
}

/// A scanner connected over USB.
pub struct UsbScanner<P = Box<dyn Pipe + Send>> {
    wire: Wire<P>,
    model: &'static UsbModel,
    device: Inquiry,
    caps: Capabilities,
    warnings: Vec<String>,
    /// It answers the 32 byte status (not known of every model).
    long_status: bool,
    /// How it sends the colours, as far as is known.
    order: ColorOrder,
    /// Whom to sign in as, once the scanner told.
    user_id: Option<String>,
    patience: Patience,
    waking: Patience,
}

impl UsbScanner {
    /// Connects to a scanner [`find`](crate::find) listed.
    pub fn open(found: &Found) -> Result<UsbScanner, Error> {
        let pipe = UsbPipe::open(found).map_err(Error::Unreachable)?;
        Self::with_pipe(Box::new(pipe), found.model)
    }

    /// Connects to a scanner that has Windows' scanner driver.
    #[cfg(windows)]
    pub fn open_with_driver(found: &crate::DriverFound) -> Result<UsbScanner, Error> {
        let pipe = crate::DriverPipe::open(found).map_err(Error::Unreachable)?;
        Self::with_pipe(Box::new(pipe), found.model)
    }
}

/// Asks a scanner who it is and what it can do.
fn introduce<P: Pipe>(wire: &mut Wire<P>) -> Result<(Inquiry, Capabilities), Error> {
    let mut ask = |cdb: &[u8], len: usize| -> Result<Vec<u8>, Error> {
        Ok(accept(wire, |w| w.ask(cdb, len))?.data)
    };
    let device = parse_inquiry(&ask(&cdb::inquiry(), 96)?)
        .ok_or_else(|| Error::Protocol("the scanner does not name itself".into()))?;
    let caps = parse_capabilities(&ask(&cdb::capabilities(), CAPABILITIES_LEN.into())?)
        .ok_or_else(|| Error::Protocol("capabilities unreadable".into()))?;
    Ok((device, caps))
}

/// One side while it is read.
struct Image {
    side: Side,
    width: u32,
    /// Bytes at most, by the size the scanner names.
    full: usize,
    /// Inverted and in the order the scanner sends it.
    raw: Vec<u8>,
    /// The last read brought less than asked.
    short: bool,
    done: bool,
}

impl Image {
    fn line(&self) -> usize {
        self.width as usize * 3
    }

    /// What to ask for next: whole lines, an even number of bytes unless it is the rest.
    fn next(&self) -> usize {
        let line = self.line();
        let lines = (CHUNK / line).max(2) / 2 * 2;
        (lines * line).min(self.full - self.raw.len())
    }

    fn into_page(mut self, sheet: u32, dpi: u16, order: ColorOrder) -> Result<Page, Error> {
        if self.raw.is_empty() {
            return Err(Error::Protocol(format!(
                "sheet {sheet}: no image of the {}",
                match self.side {
                    Side::Front => "front",
                    Side::Back => "back",
                }
            )));
        }
        let line = self.line();
        // a last line that is not whole is kept, white after its end
        self.raw.resize(self.raw.len().next_multiple_of(line), 0);
        for b in &mut self.raw {
            *b = !*b;
        }
        order.sort(&mut self.raw, self.width as usize);
        let height = (self.raw.len() / line) as u32;
        let mut jpeg = Vec::new();
        let mut encoder = JpegEncoder::new_with_quality(Cursor::new(&mut jpeg), QUALITY);
        encoder.set_pixel_density(PixelDensity::dpi(dpi));
        encoder
            .encode(&self.raw, self.width, height, ExtendedColorType::Rgb8)
            .map_err(|e| Error::Protocol(format!("sheet {sheet}: {e}")))?;
        Ok(Page {
            side: self.side,
            sheet,
            jpeg,
            width: self.width,
            height,
        })
    }
}

/// Whether a hardware status tells of paper in the feeder.
fn paper(status: &[u8]) -> Result<bool, Error> {
    classic::paper_loaded(status).ok_or_else(|| Error::Protocol("status too short".into()))
}

/// Whether the sense data is only a remark: the end of the paper or a short read.
fn harmless(s: &Sense) -> bool {
    s.key == 0
}

/// Unit attention: something changed since the last command (switched on, cover closed), and
/// this one was not carried out.
fn attention(s: &Sense) -> bool {
    s.key == 6
}

impl<P: Pipe> UsbScanner<P> {
    pub(crate) fn with_pipe(pipe: P, model: &'static UsbModel) -> Result<Self, Error> {
        let mut wire = Wire::new(pipe);
        let mut again = 2;
        let (device, caps) = loop {
            match introduce(&mut wire) {
                // a program that ended in the middle of a command left its answer unread
                Err(Error::Protocol(_) | Error::Timeout(_)) if again > 0 => {
                    again -= 1;
                    wire.drain()?;
                }
                done => break done?,
            }
        };
        Ok(UsbScanner {
            wire,
            model,
            device,
            caps,
            warnings: Vec::new(),
            long_status: !model.old,
            order: ColorOrder::Rgb,
            user_id: None,
            patience: Patience::DEFAULT,
            waking: Patience::WAKING,
        })
    }

    #[cfg(test)]
    pub(crate) fn hurry(&mut self) {
        self.patience = Patience {
            poll: Duration::from_millis(1),
            limit: Duration::from_millis(50),
        };
        self.waking = self.patience;
    }

    /// Model and firmware as the scanner names them.
    pub fn device(&self) -> &Inquiry {
        &self.device
    }

    /// What it says it can do.
    pub fn capabilities(&self) -> &Capabilities {
        &self.caps
    }

    /// Settings the scanner refused in the last scan, for a log. The scan went on without them.
    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }

    /// The raw hardware status, 12 bytes.
    pub fn status(&mut self) -> Result<Vec<u8>, Error> {
        Ok(accept(&mut self.wire, |w| w.ask(&cdb::status(), 12))?.data)
    }

    /// Whether a transfer failed: nothing more is sent over this connection.
    pub(crate) fn is_broken(&self) -> bool {
        self.wire.is_broken()
    }

    /// Which model it is.
    pub fn model(&self) -> &'static UsbModel {
        self.model
    }

    /// The hardware status as over Wi-Fi, with the Scan button. A scanner that refuses the 32
    /// bytes is asked for 12 from then on; what is missing counts as 0.
    pub fn hardware_status(&mut self) -> Result<lectoscan_proto::status::Status, Error> {
        let mut data = Vec::new();
        if self.long_status {
            match accept(&mut self.wire, |w| w.ask(&cdb::long_status(), 32)) {
                Ok(r) => data = r.data,
                Err(Error::Scanner(s)) if s.key == 5 => self.long_status = false,
                Err(e) => return Err(e),
            }
        }
        if !self.long_status {
            data = self.status()?;
        }
        if data.len() < 5 {
            return Err(Error::Protocol("status too short".into()));
        }
        data.resize(data.len().max(32), 0);
        if self.model.old {
            // held; let go it shows as the press of the others, in one answer
            data[4] |= data[4] >> 5 & 1;
        }
        // over the network the press of the Scan button, over USB set for no reason (iX1600)
        data[14] &= !0x20;
        Ok(lectoscan_proto::status::Status(data))
    }

    /// Whether its Wi-Fi is on. An iX1600 does not scan over USB then.
    pub fn wifi_on(&mut self) -> Result<bool, Error> {
        Ok(self.hardware_status()?.0[16] & 0xe0 != 0)
    }

    /// Whether there is paper in the feeder.
    pub fn paper_loaded(&mut self) -> Result<bool, Error> {
        paper(&self.status()?)
    }

    /// Scans until the feeder is empty and hands on each page once its sheet is read. Pages come
    /// in colour; gray is made from them, as over Wi-Fi. `cancel` is looked at all the time.
    pub fn scan_each(
        &mut self,
        settings: ScanSettings,
        cancel: &AtomicBool,
        on_page: impl FnMut(Page),
    ) -> Result<End, Error> {
        self.scan_until(settings, &Stop::default(), cancel, on_page)
    }

    /// Like [`scan_each`](Self::scan_each), until the person asks for `stop`: that finishes the
    /// sheet being read, where `cancel` lets go of it at once.
    pub fn scan_until(
        &mut self,
        settings: ScanSettings,
        stop: &Stop,
        cancel: &AtomicBool,
        mut on_page: impl FnMut(Page),
    ) -> Result<End, Error> {
        self.warnings.clear();
        if settings.dpi == 0 || settings.dpi > self.caps.max_dpi {
            return Err(Error::Rejected(format!("{} dpi", settings.dpi)));
        }
        if !self.caps.color {
            return Err(Error::NotSupported {
                model: self.model.name,
                what: "scanning over USB without colour",
            });
        }
        let status = self.patiently(|w| w.ask(&cdb::status(), 12))?.data;
        if !paper(&status)? {
            self.free_panel();
            return Err(Error::FeederEmpty);
        }
        let start = Instant::now();
        let mut waited = 0;
        loop {
            // each try says the same
            self.warnings.clear();
            if waited > 0 {
                let ms = start.elapsed().as_millis();
                self.warnings.push(format!(
                    "not ready to feed, asked {waited} times more, {ms} ms"
                ));
            }
            let mut read = 0;
            let result = self.run(settings, stop, cancel, &mut |p| {
                read += 1;
                on_page(p);
            });
            if self.wire.is_broken() && matches!(result, Err(Error::Protocol(_))) {
                // it still answers: told to stop it lets go of the sheet
                let _ = self.wire.drain();
            }
            if !self.wire.is_broken() {
                // after a whole scan too. The first error counts, not one about stopping
                let _ = self.wire.put(&cdb::end_job(), &[]);
            }
            // just opened it is not ready to feed; no paper moved then, so it is asked again
            let waking = matches!(&result, Err(Error::Scanner(s)) if s.is_not_ready());
            if !waking || read > 0 || start.elapsed() > self.waking.limit {
                self.free_panel();
                return result;
            }
            waited += 1;
            std::thread::sleep(self.waking.poll);
            if cancel.load(Ordering::SeqCst) || stop.asked() {
                self.free_panel();
                return Ok(End::Cancelled);
            }
            // what it was told before it was ready may be lost; refused, the feed shows it
            if let Err(e @ (Error::Unreachable(_) | Error::Timeout(_))) = self.sign_in() {
                return Err(e);
            }
        }
    }

    /// Ends "Scanning" on the touch panel, also after a press that brought no scan.
    fn free_panel(&mut self) {
        if self.model.panel && !self.wire.is_broken() {
            // the pages are read by now: a refusal changes nothing about them
            let _ = self.wire.put(&cdb::end_feed(), &[]);
            let done = usb_panel::panel_done();
            let _ = self.wire.put(&cdb::mode_select(12), &done);
        }
    }

    /// Tells a scanner with a touch panel that a computer is there: without that its Scan button
    /// is locked. Nothing on the scanner is changed by it. Call it again now and then. `false`
    /// if the scanner has no such panel.
    pub fn sign_in(&mut self) -> Result<bool, Error> {
        if !self.model.panel {
            return Ok(false);
        }
        self.must(&cdb::ready(), &[])?;
        if self.user_id.is_none() {
            let users = self.exchange(Subject::Users, None)?;
            let id = users
                .as_ref()
                .and_then(usb_panel::user_id)
                .ok_or_else(|| Error::List("no profile on the scanner".into()))?;
            self.user_id = Some(id.to_owned());
        }
        let me = usb_panel::sign_in(self.user_id.as_deref().unwrap_or_default());
        self.exchange(Subject::Session, Some(&me))?;
        self.must(&cdb::mode_select(12), &usb_panel::panel_ready())?;
        Ok(true)
    }

    /// The profile chosen on the touch panel; `None` if there is none.
    pub fn selected_profile(&mut self) -> Result<Option<SelectedProfile>, Error> {
        if !self.model.panel {
            return Ok(None);
        }
        match self.exchange(Subject::Session, None)? {
            Some(v) => parse_selected_profile(&v).map_err(Error::UserList),
            None => Ok(None),
        }
    }

    /// Reads a document of the touch panel, or writes one; the answer, if there is one.
    fn exchange(
        &mut self,
        subject: Subject,
        document: Option<&[u8]>,
    ) -> Result<Option<Value>, Error> {
        let block = usb_panel::block(subject, document);
        self.step(usb_panel::Step::Announce(&block))?;
        self.step(usb_panel::Step::Block(&block))?;
        let ack = self.step(usb_panel::Step::Ask)?;
        let waiting = usb_panel::waiting(&ack)
            .ok_or_else(|| Error::Protocol("panel: unusable answer length".into()))?;
        let mut answer = None;
        if waiting > 0 {
            self.send_step(usb_panel::Step::Fetch(waiting))?;
            let raw = self.receive(usb_panel::answer_len(waiting))?;
            answer = usb_panel::document(&raw);
        }
        self.step(usb_panel::Step::End)?;
        Ok(answer)
    }

    fn step(&mut self, step: usb_panel::Step) -> Result<Vec<u8>, Error> {
        self.send_step(step)?;
        self.receive(usb_panel::ACK_LEN)
    }

    fn send_step(&mut self, step: usb_panel::Step) -> Result<(), Error> {
        let p = step.parameters();
        let len = u16::try_from(p.len())
            .map_err(|_| Error::Protocol("panel: document too long".into()))?;
        self.must(&cdb::send_long_diagnostic(len), &p)
    }

    fn receive(&mut self, len: usize) -> Result<Vec<u8>, Error> {
        let cdb = cdb::read_diagnostic(len as u16);
        Ok(accept(&mut self.wire, |w| w.get(&cdb, len))?.data)
    }

    fn run(
        &mut self,
        settings: ScanSettings,
        stop: &Stop,
        cancel: &AtomicBool,
        on_page: &mut dyn FnMut(Page),
    ) -> Result<End, Error> {
        let sides: &[Side] = if settings.duplex && self.caps.duplex {
            &[Side::Front, Side::Back]
        } else {
            &[Side::Front]
        };
        let area = Area::new(&self.caps, settings.dpi);
        if area.width == 0 || area.height == 0 {
            return Err(Error::Protocol("the scanner names no scan area".into()));
        }
        self.prepare(&area, sides, settings.double_feed)?;
        for sheet in 1..=MAX_SHEETS {
            if cancel.load(Ordering::SeqCst) || stop.asked() {
                return Ok(End::Cancelled);
            }
            if !self.feed(sides)? {
                return if sheet == 1 {
                    Err(Error::FeederEmpty)
                } else {
                    Ok(End::FeederEmpty)
                };
            }
            stop.heard();
            let Some(images) = self.read_sheet(&area, sides, stop, cancel)? else {
                return Ok(End::Cancelled);
            };
            // both sides first: a sheet is handed on whole or not at all
            let pages = images
                .into_iter()
                .map(|i| i.into_page(sheet, settings.dpi, self.order))
                .collect::<Result<Vec<_>, _>>()?;
            pages.into_iter().for_each(&mut *on_page);
        }
        Err(Error::Protocol(format!(
            "more than {MAX_SHEETS} sheets in one scan; scan stopped"
        )))
    }

    /// Everything before the first sheet.
    fn prepare(&mut self, area: &Area, sides: &[Side], double_feed: bool) -> Result<(), Error> {
        if self.model.early {
            let p = classic::preread(area);
            self.wish("resolution", &cdb::send_diagnostic(32), &p)?;
        }
        let mode = cdb::mode_select(12);
        if self.model.panel {
            self.wish("panel", &mode, &usb_panel::panel_scanning())?;
            self.wish("sheet count", &mode, &usb_panel::count_from_zero())?;
        }
        self.wish("page length", &mode, &classic::page_length_mode())?;
        self.wish("buffer", &mode, &classic::buffer_mode())?;
        let df = classic::double_feed_mode(double_feed);
        if !self.model.ultrasound {
            // it has nothing to notice them with
        } else if double_feed {
            // two sheets at once would lose one without a word: no scan without it
            self.must(&mode, &df)?;
        } else {
            self.wish("double feed", &mode, &df)?;
        }
        let gamma = self.caps.needs_gamma;
        self.set_windows(area, sides, gamma)?;
        if gamma {
            let depth = if self.model.early { 8 } else { self.caps.depth };
            let t = classic::plain_gamma(depth);
            self.must(&cdb::send_gamma(t.len() as u32), &t)?;
        }
        if self.model.early {
            let q = classic::quantisation();
            self.wish("tables", &cdb::send_quantisation(q.len() as u32), &q)?;
        }
        if self.caps.control {
            self.lamp()?;
        }
        Ok(())
    }

    /// Sets the scan area and colour of each side. Refused, the scanner may only want the colours
    /// in another order.
    fn set_windows(&mut self, area: &Area, sides: &[Side], gamma: bool) -> Result<(), Error> {
        let known = self.order;
        let others = ColorOrder::ALL.into_iter().filter(|&o| o != known);
        let mut first = None;
        for order in std::iter::once(known).chain(others) {
            let w = classic::windows(area, sides, gamma, order);
            match self.must(&cdb::set_window(w.len() as u32), &w) {
                Ok(()) => {
                    if order != known {
                        self.warnings.push(format!("colours come as {order:?}"));
                    }
                    self.order = order;
                    return Ok(());
                }
                Err(e @ Error::Scanner(s)) if s.key == 5 => {
                    first.get_or_insert(e);
                }
                Err(e) => return Err(e),
            }
        }
        // the refusal of what it should take says the most
        Err(first.unwrap_or(Error::Busy))
    }

    /// Lamp on; a cold one may need several tries.
    fn lamp(&mut self) -> Result<(), Error> {
        let start = Instant::now();
        loop {
            match self.wire.put(&cdb::lamp_on(), &[])?.status {
                Status::Good => return Ok(()),
                Status::Check { sense, .. } if sense.key == 5 => {
                    self.warnings
                        .push(format!("lamp: {}", Error::Scanner(sense)));
                    return Ok(());
                }
                Status::Check { sense, .. } if sense.is_cover_open() || sense.is_fault() => {
                    return Err(Error::Scanner(sense));
                }
                _ if start.elapsed() > self.patience.limit => {
                    self.warnings.push("lamp: not ready".into());
                    return Ok(());
                }
                _ => std::thread::sleep(self.patience.poll),
            }
        }
    }

    /// A setting the scan can do without.
    fn wish(&mut self, what: &str, cdb: &[u8], out: &[u8]) -> Result<(), Error> {
        match self.must(cdb, out) {
            Err(Error::Scanner(s)) if s.key == 5 => {
                self.warnings.push(format!(
                    "{what} refused, went on without it: {}",
                    Error::Scanner(s)
                ));
                Ok(())
            }
            other => other,
        }
    }

    fn must(&mut self, cdb: &[u8], out: &[u8]) -> Result<(), Error> {
        self.patiently(|w| w.put(cdb, out)).map(|_| ())
    }

    /// Asks again as long as the scanner is busy, up to the usual limit.
    fn patiently(
        &mut self,
        mut run: impl FnMut(&mut Wire<P>) -> Result<Reply, Error>,
    ) -> Result<Reply, Error> {
        let start = Instant::now();
        loop {
            match accept(&mut self.wire, &mut run) {
                Err(Error::Busy) if start.elapsed() < self.patience.limit => {
                    std::thread::sleep(self.patience.poll);
                }
                done => return done,
            }
        }
    }

    /// Pulls in a sheet and starts reading it; `false` if there is none.
    fn feed(&mut self, sides: &[Side]) -> Result<bool, Error> {
        let ids: Vec<u8> = sides.iter().map(|&s| classic::window_id(s)).collect();
        match self.must(&cdb::feed(), &[]) {
            Err(Error::Scanner(s)) if s.is_feeder_empty() => return Ok(false),
            fed => fed?,
        }
        if !self.model.early {
            for _ in 0..3 {
                if self.wire.put(&cdb::ready(), &[])?.status == Status::Good {
                    break;
                }
            }
        }
        match self.must(&cdb::scan(ids.len() as u8), &ids) {
            Err(Error::Scanner(s)) if s.is_feeder_empty() => Ok(false),
            other => other.map(|()| true),
        }
    }

    /// Reads all sides of a sheet, in turns; `None` if cancelled.
    fn read_sheet(
        &mut self,
        area: &Area,
        sides: &[Side],
        stop: &Stop,
        cancel: &AtomicBool,
    ) -> Result<Option<Vec<Image>>, Error> {
        let mut images = Vec::new();
        for &side in sides {
            images.push(self.start_image(area, side)?);
        }
        let mut last = Instant::now();
        let mut paper_ended = false;
        while images.iter().any(|i| !i.done) {
            let mut progress = false;
            for k in 0..images.len() {
                if cancel.load(Ordering::SeqCst) {
                    return Ok(None);
                }
                // the back never gets ahead of the front, which the scanner reads first
                let front = (images[0].done, images[0].raw.len());
                let image = &mut images[k];
                if image.done || (k > 0 && !front.0 && image.raw.len() > front.1) {
                    continue;
                }
                let (some, ended) = self.read_chunk(image)?;
                progress |= some || image.done;
                paper_ended |= ended;
                if paper_ended {
                    // a side whose last read was short has nothing more to come
                    for i in &mut images {
                        progress |= i.short && !i.done;
                        i.done |= i.short;
                    }
                }
            }
            if progress {
                stop.heard();
                last = Instant::now();
            } else if last.elapsed() > self.patience.limit {
                return Err(Error::Timeout(Step::ScsiReply));
            } else {
                std::thread::sleep(self.patience.poll);
            }
        }
        Ok(Some(images))
    }

    /// The size of a side's image: what the scanner says, else what was asked for.
    fn start_image(&mut self, area: &Area, side: Side) -> Result<Image, Error> {
        let r = self.patiently(|w| w.get(&cdb::read_size(side), 32));
        let (width, height) = match r {
            Ok(r) => classic::parse_pixel_size(&r.data).unwrap_or((area.width, area.height)),
            Err(Error::Scanner(s)) if s.key == 5 => (area.width, area.height),
            Err(e) => return Err(e),
        };
        // the scanner may round, but an image much larger than the window is nonsense
        if width > area.width * 2 || height > area.height * 2 {
            return Err(Error::Protocol(format!(
                "image of {width} x {height} pixels, {} x {} asked",
                area.width, area.height
            )));
        }
        Ok(Image {
            side,
            width,
            full: width as usize * 3 * height as usize,
            raw: Vec::new(),
            short: false,
            done: false,
        })
    }

    /// One read. Returns whether data came and whether the paper has ended.
    fn read_chunk(&mut self, image: &mut Image) -> Result<(bool, bool), Error> {
        let len = image.next();
        if image.raw.is_empty() && self.caps.control && !self.image_ready(image.side, len)? {
            return Ok((false, false));
        }
        let r = self
            .wire
            .get(&cdb::read_image(image.side, len as u32), len)?;
        let ended = match r.status {
            Status::Busy => return Ok((false, false)),
            Status::Good => {
                image.short = false;
                false
            }
            Status::Check { sense, .. } if sense.is_busy() || attention(&sense) => {
                // whatever came with it is no image data
                return Ok((false, false));
            }
            Status::Check { sense, short } if harmless(&sense) => {
                image.short = short;
                sense.eom
            }
            Status::Check { sense, .. } => return Err(Error::Scanner(sense)),
        };
        image.raw.extend_from_slice(&r.data);
        image.done = image.raw.len() >= image.full;
        Ok((!r.data.is_empty(), ended))
    }

    /// Asks whether the first bytes of a side are there. Scanners that do not know the question
    /// are taken as ready.
    fn image_ready(&mut self, side: Side, len: usize) -> Result<bool, Error> {
        let r = self.wire.put(&cdb::image_ready(side, len as u32), &[])?;
        match r.status {
            Status::Good => Ok(true),
            Status::Busy => Ok(false),
            Status::Check { sense, .. } if sense.is_busy() => Ok(false),
            Status::Check { sense, .. } if sense.key == 3 || sense.is_fault() => {
                Err(Error::Scanner(sense))
            }
            Status::Check { .. } => Ok(true),
        }
    }
}

/// Runs a command that has to succeed; once more if the scanner only wanted to report a change.
fn accept<P: Pipe>(
    wire: &mut Wire<P>,
    mut run: impl FnMut(&mut Wire<P>) -> Result<Reply, Error>,
) -> Result<Reply, Error> {
    let mut again = true;
    loop {
        let r = run(wire)?;
        match &r.status {
            Status::Good => return Ok(r),
            Status::Busy => return Err(Error::Busy),
            Status::Check { sense, .. } if sense.is_busy() => return Err(Error::Busy),
            Status::Check { sense, .. } if harmless(sense) => return Ok(r),
            Status::Check { sense, .. } if attention(sense) && again => again = false,
            Status::Check { sense, .. } => return Err(Error::Scanner(*sense)),
        }
    }
}
