//! A scanner on the USB port, used in place of a Wi-Fi session.
//!
//! The USB calls block, so they run on threads of their own. Nothing is paired: whoever may open
//! the device can scan (Linux: `packaging/linux/70-lectoscan-usb.rules`).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use lectoscan_net::{Error, Inquiry, Model, Page, ScanSettings, Stop};
use lectoscan_proto::status::Status;
use lectoscan_proto::users::SelectedProfile;

use tokio::sync::oneshot;
use tokio::task::JoinHandle;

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
    /// Whether other programs can talk to a scanner there at the same time as this one, as
    /// Windows' scanner driver allows it.
    fn shared(&self) -> bool {
        false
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
        // the other devices are asked only when there is none with that driver
        crate::find_with_driver().is_ok_and(|f| !f.is_empty())
            || crate::find_with_winusb().is_ok_and(|f| !f.is_empty())
    }

    fn shared(&self) -> bool {
        crate::find_with_driver().is_ok_and(|f| !f.is_empty())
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

/// Sets the flag when dropped: a scan nobody waits for any more stops.
struct StopOnDrop(Arc<AtomicBool>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

fn gone() -> Error {
    Error::Unreachable(std::io::ErrorKind::NotConnected.into())
}

/// A connection over USB.
pub struct UsbLink {
    /// Away while a call runs.
    scanner: Option<UsbScanner>,
    /// The call that runs, or that nobody waited for to the end: it gives the scanner back.
    running: Option<JoinHandle<UsbScanner>>,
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
            running: None,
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

    /// Waits for the scanner when a call nobody waited for still has it.
    async fn back(&mut self) -> Result<(), Error> {
        if let Some(job) = &mut self.running {
            let s = job.await;
            self.running = None;
            self.scanner = Some(s.map_err(|_| gone())?);
        }
        Ok(())
    }

    /// Waits until the scanner let go of the sheet of a scan nobody waits for any more. An error
    /// when it did not answer at all: the connection is of no use then and has to be opened anew.
    pub async fn release(&mut self) -> Result<(), Error> {
        self.back().await?;
        match &self.scanner {
            Some(s) if !s.is_broken() => Ok(()),
            _ => Err(gone()),
        }
    }

    /// Runs `f` on a thread of its own.
    async fn call<T: Send + 'static>(
        &mut self,
        f: impl FnOnce(&mut UsbScanner) -> T + Send + 'static,
    ) -> Result<T, Error> {
        self.back().await?;
        let mut s = self.scanner.take().ok_or_else(gone)?;
        let (tx, rx) = oneshot::channel();
        self.running = Some(tokio::task::spawn_blocking(move || {
            let _ = tx.send(f(&mut s));
            s
        }));
        let r = rx.await;
        self.back().await?;
        r.map_err(|_| gone())
    }

    /// The profile chosen on the touch panel.
    pub async fn selected_profile(&mut self) -> Result<Option<SelectedProfile>, Error> {
        self.call(UsbScanner::selected_profile).await?
    }

    pub fn model(&self) -> &'static Model {
        self.model
    }

    /// Model and firmware as the scanner names them.
    pub fn device(&self) -> &Inquiry {
        &self.device
    }

    /// What did not go as asked since the last call, for the log.
    pub fn take_warnings(&mut self) -> Vec<String> {
        std::mem::take(&mut self.warnings)
    }

    /// Paper, button and errors. A press of the button is told once.
    pub async fn status(&mut self) -> Result<Status, Error> {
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

    /// Scans every sheet in the feeder and hands on each page as soon as its sheet is read.
    pub async fn scan_each(
        &mut self,
        settings: ScanSettings,
        on_page: impl FnMut(Page) + Send,
    ) -> Result<(), Error> {
        self.scan_until(settings, &Stop::default(), on_page).await
    }

    /// Like [`scan_each`](Self::scan_each), until `stop` is asked for: the sheet being read is
    /// finished, and the scan ends with [`Error::Cancelled`].
    pub async fn scan_until(
        &mut self,
        settings: ScanSettings,
        stop: &Stop,
        mut on_page: impl FnMut(Page) + Send,
    ) -> Result<(), Error> {
        self.back().await?;
        let mut s = self.scanner.take().ok_or_else(gone)?;
        let dropped = StopOnDrop(Arc::default());
        let cancel = dropped.0.clone();
        let stop = stop.clone();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let (end, ended) = oneshot::channel();
        self.running = Some(tokio::task::spawn_blocking(move || {
            let _ = end.send(s.scan_until(settings, &stop, &cancel, |p| {
                let _ = tx.send(p);
            }));
            s
        }));
        // ends when the scan has: the sender goes with it
        while let Some(p) = rx.recv().await {
            on_page(p);
        }
        let done = ended.await;
        self.back().await?;
        if let Some(s) = &self.scanner {
            self.warnings = s.warnings().to_vec();
        }
        match done.map_err(|_| gone())?? {
            End::FeederEmpty => Ok(()),
            // told as an error of the connection when that is of no use any more
            End::Cancelled => self.release().await.and(Err(Error::Cancelled)),
        }
    }
}
