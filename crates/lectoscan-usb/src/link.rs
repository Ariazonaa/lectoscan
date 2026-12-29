//! A scanner on the USB port, used in place of a Wi-Fi session: [`Link`] is either of the two, or
//! a scanner of another maker ([`SaneLink`]).
//!
//! The USB calls block, so they run on threads of their own. Nothing is paired: whoever may open
//! the device can scan (Linux: `packaging/linux/70-lectoscan-usb.rules`).

use std::sync::Arc;
use std::time::{Duration, Instant};

use lectoscan_net::{
    Counters, DEFAULT_POLL, Error, Inquiry, Model, Page, ScanSettings, Session, Trigger,
};
use lectoscan_proto::status::Status;
use lectoscan_proto::users::SelectedProfile;

pub use crate::sane::SaneLink;
use crate::sane::StopOnDrop;
use crate::{End, UsbScanner};

/// Whether Lectoscan looks for scanners on USB on this system (macOS: not tried on a real one yet).
pub const SUPPORTED: bool = cfg!(any(target_os = "linux", target_os = "macos", windows));

/// Pause between two looks at the status: over USB a press of the Scan button may show in one
/// answer only.
pub const POLL: Duration = Duration::from_millis(50);

/// How often this computer signs in again, so that the panel's Scan button stays unlocked.
const SIGN_IN_AGAIN: Duration = Duration::from_secs(300);

/// How soon it tries again when the scanner refused, as one does that was just opened. Each
/// further refusal doubles it, up to [`SIGN_IN_AGAIN`].
const SIGN_IN_REFUSED: Duration = Duration::from_secs(1);

/// Where scanners are plugged in.
pub trait Port: Send + Sync {
    /// Whether a known scanner is there, without talking to it.
    fn present(&self) -> bool;
    /// Connects to it; `None` if there is none.
    fn open(&self) -> Option<Result<UsbScanner, Error>>;
    /// The names of the known scanners there, without talking to them.
    fn names(&self) -> Vec<&'static str> {
        Vec::new()
    }
    /// Connects to the one of this name; `None` if it is not there.
    fn open_named(&self, name: &str) -> Option<Result<UsbScanner, Error>> {
        self.names().contains(&name).then(|| self.open())?
    }
}

/// This computer's USB ports.
pub struct System;

/// The scanners on this computer's USB ports, without talking to them.
pub fn plugged_in() -> Vec<&'static lectoscan_proto::classic::UsbModel> {
    // no USB at all (a container without the devices) is no scanner
    #[cfg(windows)]
    {
        let with_driver = crate::find_with_driver().unwrap_or_default();
        let winusb = crate::find_with_winusb().unwrap_or_default();
        let with_driver = with_driver.iter().map(|f| f.model);
        with_driver.chain(winusb.iter().map(|f| f.model)).collect()
    }
    #[cfg(not(windows))]
    {
        let found = crate::find().unwrap_or_default();
        found.iter().map(|f| f.model).collect()
    }
}

#[cfg(not(windows))]
impl Port for System {
    fn present(&self) -> bool {
        !plugged_in().is_empty()
    }

    fn open(&self) -> Option<Result<UsbScanner, Error>> {
        let found = crate::find().ok()?;
        found.first().map(UsbScanner::open)
    }

    fn names(&self) -> Vec<&'static str> {
        plugged_in().iter().map(|m| m.name).collect()
    }

    fn open_named(&self, name: &str) -> Option<Result<UsbScanner, Error>> {
        let found = crate::find().ok()?;
        let f = found.iter().find(|f| f.model.name == name)?;
        Some(UsbScanner::open(f))
    }
}

/// Through the scanner driver that Windows fetches when a ScanSnap is plugged in, else through
/// WinUSB.
#[cfg(windows)]
impl Port for System {
    fn present(&self) -> bool {
        !plugged_in().is_empty()
    }

    fn open(&self) -> Option<Result<UsbScanner, Error>> {
        let found = crate::find_with_driver().unwrap_or_default();
        if let Some(f) = found.first() {
            return Some(UsbScanner::open_with_driver(f));
        }
        let found = crate::find_with_winusb().unwrap_or_default();
        found.first().map(UsbScanner::open)
    }

    fn names(&self) -> Vec<&'static str> {
        plugged_in().iter().map(|m| m.name).collect()
    }

    fn open_named(&self, name: &str) -> Option<Result<UsbScanner, Error>> {
        let found = crate::find_with_driver().unwrap_or_default();
        if let Some(f) = found.iter().find(|f| f.model.name == name) {
            return Some(UsbScanner::open_with_driver(f));
        }
        let found = crate::find_with_winusb().unwrap_or_default();
        let f = found.iter().find(|f| f.model.name == name)?;
        Some(UsbScanner::open(f))
    }
}

fn gone() -> Error {
    Error::Unreachable(std::io::ErrorKind::NotConnected.into())
}

/// A connection over USB.
pub struct UsbLink {
    /// Away while a call runs; not back if the caller stopped waiting for it.
    scanner: Option<UsbScanner>,
    model: &'static Model,
    device: Inquiry,
    /// The Scan button was down at the last look: one press is reported once.
    button: bool,
    /// The scanner slept at the last look.
    asleep: bool,
    /// When it last signed in or tried to, and how long until the next time.
    signed_in: Instant,
    next_sign_in: Duration,
    warnings: Vec<String>,
}

/// Signs in on the touch panel. A scanner that refuses scans all the same, only its button stays
/// locked: that is a warning. A broken connection is an error.
fn sign_in(s: &mut UsbScanner) -> Result<Option<String>, Error> {
    match s.sign_in() {
        Ok(_) => Ok(None),
        Err(e @ (Error::Unreachable(_) | Error::Timeout(_))) => Err(e),
        Err(e) => Ok(Some(format!(
            "signing in on the scanner refused, trying again shortly (its Scan button may be locked until then): {e}"
        ))),
    }
}

impl UsbLink {
    /// Connects to the scanner at `port` (the first one, or the one called `name`) and tells
    /// whether its Wi-Fi is on; `None` without a scanner.
    pub async fn open(
        port: Arc<dyn Port>,
        name: Option<String>,
    ) -> Option<Result<(UsbLink, bool), Error>> {
        let opened = tokio::task::spawn_blocking(move || {
            let opened = match name {
                Some(n) => port.open_named(&n),
                None => port.open(),
            };
            Some(opened?.and_then(|mut s| {
                let wifi = s.wifi_on()?;
                let warning = if wifi { None } else { sign_in(&mut s)? };
                Ok((s, wifi, warning))
            }))
        });
        let (scanner, wifi, warning) = match opened.await.unwrap_or_else(|_| Some(Err(gone())))? {
            Ok(o) => o,
            Err(e) => return Some(Err(e)),
        };
        let name = scanner.model().name;
        let Some(model) = Model::over_usb(name) else {
            return Some(Err(Error::NotSupported {
                model: name,
                what: "scanning over USB",
            }));
        };
        let link = UsbLink {
            model,
            device: scanner.device().clone(),
            scanner: Some(scanner),
            button: false,
            asleep: false,
            signed_in: Instant::now(),
            next_sign_in: if warning.is_some() {
                SIGN_IN_REFUSED
            } else {
                SIGN_IN_AGAIN
            },
            warnings: warning.into_iter().collect(),
        };
        Some(Ok((link, wifi)))
    }

    /// Runs `f` on a thread of its own.
    async fn call<T: Send + 'static>(
        &mut self,
        f: impl FnOnce(&mut UsbScanner) -> T + Send + 'static,
    ) -> Result<T, Error> {
        let mut s = self.scanner.take().ok_or_else(gone)?;
        let job = tokio::task::spawn_blocking(move || {
            let r = f(&mut s);
            (s, r)
        });
        let (s, r) = job.await.map_err(|_| gone())?;
        self.scanner = Some(s);
        Ok(r)
    }

    /// The profile chosen on the touch panel.
    pub async fn selected_profile(&mut self) -> Result<Option<SelectedProfile>, Error> {
        self.call(UsbScanner::selected_profile).await?
    }

    async fn status(&mut self) -> Result<Status, Error> {
        let mut status = self.call(UsbScanner::hardware_status).await??;
        let asleep = status.0[4] & 0x80 != 0;
        if (self.asleep && !asleep) || self.signed_in.elapsed() > self.next_sign_in {
            // refused once, it was said when the connection opened
            let refused = self.call(sign_in).await??.is_some();
            self.next_sign_in = match refused {
                false => SIGN_IN_AGAIN,
                true if self.next_sign_in >= SIGN_IN_AGAIN => SIGN_IN_REFUSED,
                true => (self.next_sign_in * 2).min(SIGN_IN_AGAIN),
            };
            self.signed_in = Instant::now();
        }
        self.asleep = asleep;
        let down = status.button_requested();
        if down && self.button {
            // still the same press
            status.0[4] &= !0x01;
        }
        self.button = down;
        Ok(status)
    }

    async fn scan_each(
        &mut self,
        settings: ScanSettings,
        mut on_page: impl FnMut(Page) + Send,
    ) -> Result<(), Error> {
        let mut s = self.scanner.take().ok_or_else(gone)?;
        let stop = StopOnDrop(Arc::default());
        let cancel = stop.0.clone();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let job = tokio::task::spawn_blocking(move || {
            let done = s.scan_each(settings, &cancel, |p| {
                let _ = tx.send(p);
            });
            (s, done)
        });
        // ends when the scan has: the sender goes with it
        while let Some(p) = rx.recv().await {
            on_page(p);
        }
        let (s, done) = job.await.map_err(|_| gone())?;
        self.warnings = s.warnings().to_vec();
        self.scanner = Some(s);
        done.map(|end| match end {
            End::FeederEmpty | End::Cancelled => (),
        })
    }
}

/// An open connection to the scanner.
pub enum Link {
    /// Over the network.
    Net(Session),
    /// Over a USB cable.
    Usb(Box<UsbLink>),
    /// Another maker's, through SANE.
    Sane(Box<SaneLink>),
}

impl Link {
    /// Whether it is on USB.
    pub fn is_usb(&self) -> bool {
        matches!(self, Link::Usb(_))
    }

    /// What differs for this scanner.
    pub fn model(&self) -> &'static Model {
        match self {
            Link::Net(s) => s.model(),
            Link::Usb(u) => u.model,
            Link::Sane(s) => s.model,
        }
    }

    /// Model and firmware as the scanner names them.
    pub fn device(&self) -> Option<&Inquiry> {
        match self {
            Link::Net(s) => s.device(),
            Link::Usb(u) => Some(&u.device),
            Link::Sane(s) => Some(&s.device),
        }
    }

    /// Paper, button and errors.
    pub async fn status(&mut self) -> Result<Status, Error> {
        match self {
            Link::Net(s) => s.status().await,
            Link::Usb(u) => u.status().await,
            Link::Sane(s) => Err(s.unknown("the status")),
        }
    }

    /// See [`Session::take_button_press`]; over USB the button is in the status.
    pub fn take_button_press(&self) -> bool {
        match self {
            Link::Net(s) => s.take_button_press(),
            Link::Usb(_) | Link::Sane(_) => false,
        }
    }

    /// See [`Session::take_notices`].
    pub fn take_notices(&self) -> Option<Vec<u32>> {
        match self {
            Link::Net(s) => s.take_notices(),
            Link::Usb(_) | Link::Sane(_) => None,
        }
    }

    /// See [`Session::rest`].
    pub fn rest(&self, on: bool) {
        if let Link::Net(s) = self {
            s.rest(on);
        }
    }

    /// See [`Session::silent_for`].
    pub fn silent_for(&self) -> std::time::Duration {
        match self {
            Link::Net(s) => s.silent_for(),
            Link::Usb(_) | Link::Sane(_) => std::time::Duration::ZERO,
        }
    }

    /// Waits until the Scan button is pressed.
    pub async fn wait_for_button(&mut self) -> Result<(), Error> {
        let pause = if self.is_usb() { POLL } else { DEFAULT_POLL };
        while !(self.status().await?.button_requested() || self.take_button_press()) {
            tokio::time::sleep(pause).await;
        }
        Ok(())
    }

    /// The page counters; not known over USB.
    pub async fn read_counters(&mut self) -> Result<Counters, Error> {
        match self {
            Link::Net(s) => s.read_counters().await,
            Link::Usb(u) => Err(Error::NotSupported {
                model: u.model.name,
                what: "page counters over USB",
            }),
            Link::Sane(s) => Err(s.unknown("page counters")),
        }
    }

    /// Scans every sheet in the feeder, see [`Session::scan`].
    pub async fn scan(
        &mut self,
        settings: ScanSettings,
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

    /// Like [`Link::scan`], but hands on each page as soon as its sheet is read.
    pub async fn scan_each(
        &mut self,
        settings: ScanSettings,
        trigger: Trigger,
        on_page: impl FnMut(Page) + Send,
    ) -> Result<(), Error> {
        match self {
            Link::Net(s) => s.scan_each(settings, trigger, on_page).await,
            Link::Usb(u) => u.scan_each(settings, on_page).await,
            Link::Sane(s) => s.scan_each(settings, on_page).await,
        }
    }

    /// What did not go as asked since the last call, for the log.
    pub fn take_warnings(&mut self) -> Vec<String> {
        match self {
            Link::Net(_) | Link::Sane(_) => Vec::new(),
            Link::Usb(u) => std::mem::take(&mut u.warnings),
        }
    }

    /// Ends the connection.
    pub async fn close(self) -> Result<(), Error> {
        match self {
            Link::Net(s) => s.close().await,
            // the device is free again once it is dropped
            Link::Usb(_) | Link::Sane(_) => Ok(()),
        }
    }
}
