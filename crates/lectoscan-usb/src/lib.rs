//! ScanSnaps over USB.
//!
//! [`find`] lists the scanners, [`UsbScanner::open`] connects to one, and
//! [`UsbScanner::scan_each`] reads sheet after sheet. Pages and errors are those of
//! `lectoscan-net`. All calls block; run them on a thread of their own.
//!
//! Built from documented facts (`docs/scanners-usb.md`), tried on an iX1600 under Linux. The app
//! uses it there only.

mod device;
#[cfg(any(test, feature = "fake"))]
pub mod fake;
mod scanner;
#[cfg(test)]
mod tests;
mod wire;

pub use device::{Found, UsbPipe, find};
pub use scanner::{End, UsbScanner};
pub use wire::Pipe;
