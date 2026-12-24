//! ScanSnaps over USB.
//!
//! [`find`] lists the scanners, [`UsbScanner::open`] connects to one, and
//! [`UsbScanner::scan_each`] reads sheet after sheet. Pages and errors are those of
//! `lectoscan-net`. All calls block; run them on a thread of their own.
//!
//! Built from documented facts (`docs/scanners-usb.md`), tried on an iX1600 under Linux. Not part
//! of the app yet.

mod device;
#[cfg(test)]
mod fake;
mod scanner;
mod wire;

pub use device::{Found, UsbPipe, find};
pub use scanner::{End, UsbScanner};
pub use wire::Pipe;
