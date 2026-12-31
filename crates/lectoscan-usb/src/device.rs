//! The USB device: finding it, and its two bulk endpoints.

use std::io;
use std::time::{Duration, Instant};

use lectoscan_proto::classic::{UsbModel, usb_model};
use nusb::transfer::{Buffer, Bulk, In, Out, TransferError};
use nusb::{Endpoint, MaybeFuture};

use crate::wire::Pipe;

const OUT: u8 = 0x02;
const IN: u8 = 0x81;

/// How long the interface may take to show up once the scanner is configured.
const INTERFACE: Duration = Duration::from_secs(2);

/// A known scanner on a USB port.
#[derive(Debug, Clone)]
pub struct Found {
    /// Which one.
    pub model: &'static UsbModel,
    device: nusb::DeviceInfo,
}

/// The known scanners connected now.
pub fn find() -> io::Result<Vec<Found>> {
    unbroken(|| {
        Ok(nusb::list_devices()
            .wait()?
            .filter_map(|device| {
                let model = usb_model(device.vendor_id(), device.product_id())?;
                Some(Found { model, device })
            })
            .collect())
    })
}

/// `ask`, whose panic is only an error: every device plugged in is asked, whatever it is, and one
/// that answers in an unexpected way must not end the program (issue #13).
fn unbroken<T>(ask: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(ask))
        .unwrap_or_else(|_| Err(io::Error::other("listing the USB devices failed")))
}

/// The known scanners that have the driver WinUSB, which people put on scanners Windows has no
/// driver for (with Zadig).
#[cfg(windows)]
pub fn find_with_winusb() -> io::Result<Vec<Found>> {
    let mut found = find()?;
    found.retain(|f| {
        let driver = f.device.driver().unwrap_or_default();
        driver.eq_ignore_ascii_case("winusb")
    });
    Ok(found)
}

/// The configuration to set on a scanner that has none: macOS configures only devices it has a
/// driver for.
fn missing_configuration(active: Option<u8>, mut known: impl Iterator<Item = u8>) -> Option<u8> {
    match active {
        Some(_) => None,
        None => known.next(),
    }
}

/// Repeats `take` for up to `limit` while what it takes is not there yet.
fn once_there<T>(limit: Duration, mut take: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    let start = Instant::now();
    loop {
        match take() {
            Err(e) if e.kind() == io::ErrorKind::NotFound && start.elapsed() < limit => {
                std::thread::sleep(Duration::from_millis(20));
            }
            done => return done,
        }
    }
}

/// The connection to a scanner; the interface is free again when it is dropped.
pub struct UsbPipe {
    out: Endpoint<Bulk, Out>,
    input: Endpoint<Bulk, In>,
}

impl UsbPipe {
    /// Takes the scanner for this program. Fails if another one holds it (ScanSnap Home, SANE),
    /// if the user may not use it (Linux: a udev rule is missing), or on Windows if it has
    /// another driver than WinUSB.
    pub fn open(found: &Found) -> io::Result<UsbPipe> {
        let device = found.device.open().wait()?;
        let active = device.active_configuration().ok();
        let missing = missing_configuration(
            active.map(|c| c.configuration_value()),
            device.configurations().map(|c| c.configuration_value()),
        );
        let wait = match missing {
            Some(c) => {
                device.set_configuration(c).wait()?;
                INTERFACE
            }
            None => Duration::ZERO,
        };
        let interface = once_there(wait, || Ok(device.claim_interface(0).wait()?))?;
        Ok(UsbPipe {
            out: interface.endpoint::<Bulk, Out>(OUT)?,
            input: interface.endpoint::<Bulk, In>(IN)?,
        })
    }
}

fn failed(e: TransferError) -> io::Error {
    match e {
        // a transfer is only ever cancelled when its time is up
        TransferError::Cancelled => io::ErrorKind::TimedOut.into(),
        e => e.into(),
    }
}

impl Pipe for UsbPipe {
    fn write(&mut self, data: &[u8], limit: Duration) -> io::Result<()> {
        let done = self
            .out
            .transfer_blocking(Buffer::from(data.to_vec()), limit);
        done.status.map_err(failed)?;
        if done.actual_len != data.len() {
            return Err(io::ErrorKind::WriteZero.into());
        }
        Ok(())
    }

    fn read(&mut self, len: usize, limit: Duration) -> io::Result<Vec<u8>> {
        // only whole packets can be asked for; a short one ends the transfer early
        let whole = len.next_multiple_of(self.input.max_packet_size());
        let done = self.input.transfer_blocking(Buffer::new(whole), limit);
        done.status.map_err(failed)?;
        let mut data = done.buffer.into_vec();
        data.truncate(done.actual_len);
        Ok(data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panic_in_the_usb_library_is_only_an_error() {
        let e = unbroken::<()>(|| panic!("a device answers in its own way")).unwrap_err();
        assert_eq!(e.to_string(), "listing the USB devices failed");
        assert_eq!(unbroken(|| Ok(3)).unwrap(), 3);
        // whatever is plugged in here; a container has no USB at all
        let _ = find();
    }

    #[test]
    fn a_scanner_the_system_left_unconfigured_gets_its_first_configuration() {
        assert_eq!(missing_configuration(None, [1, 2].into_iter()), Some(1));
        // set up already, or nothing to choose from: hands off
        assert_eq!(missing_configuration(Some(1), [1, 2].into_iter()), None);
        assert_eq!(missing_configuration(None, [].into_iter()), None);
    }

    #[test]
    fn an_interface_that_shows_up_late_is_waited_for() {
        let mut looks = 0;
        let got = once_there(Duration::from_secs(5), || {
            looks += 1;
            match looks {
                3 => Ok("interface"),
                _ => Err(io::ErrorKind::NotFound.into()),
            }
        });
        assert_eq!(got.unwrap(), "interface");
        assert_eq!(looks, 3);
    }

    #[test]
    fn other_errors_and_a_missing_interface_end_the_wait() {
        let mut looks = 0;
        let busy = once_there(Duration::from_secs(5), || -> io::Result<()> {
            looks += 1;
            Err(io::ErrorKind::ResourceBusy.into())
        });
        assert_eq!(busy.unwrap_err().kind(), io::ErrorKind::ResourceBusy);
        assert_eq!(looks, 1);
        let never = once_there(Duration::ZERO, || -> io::Result<()> {
            Err(io::ErrorKind::NotFound.into())
        });
        assert_eq!(never.unwrap_err().kind(), io::ErrorKind::NotFound);
    }

    #[test]
    fn usb_is_looked_at_on_every_desktop_system() {
        let desktop = cfg!(any(windows, target_os = "linux", target_os = "macos"));
        assert_eq!(crate::link::SUPPORTED, desktop);
    }
}
