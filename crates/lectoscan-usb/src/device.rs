//! The USB device: finding it, and its two bulk endpoints.

use std::io;
use std::time::Duration;

use lectoscan_proto::classic::{UsbModel, usb_model};
use nusb::transfer::{Buffer, Bulk, In, Out, TransferError};
use nusb::{Endpoint, MaybeFuture};

use crate::wire::Pipe;

const OUT: u8 = 0x02;
const IN: u8 = 0x81;

/// A known scanner on a USB port.
#[derive(Debug, Clone)]
pub struct Found {
    /// Which one.
    pub model: &'static UsbModel,
    device: nusb::DeviceInfo,
}

/// The known scanners connected now.
pub fn find() -> io::Result<Vec<Found>> {
    Ok(nusb::list_devices()
        .wait()?
        .filter_map(|device| {
            let model = usb_model(device.vendor_id(), device.product_id())?;
            Some(Found { model, device })
        })
        .collect())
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
        let interface = device.claim_interface(0).wait()?;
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
