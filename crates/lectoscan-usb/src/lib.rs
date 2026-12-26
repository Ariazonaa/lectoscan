//! ScanSnaps over USB.
//!
//! [`find`] lists the scanners, [`UsbScanner::open`] connects to one, and
//! [`UsbScanner::scan_each`] reads sheet after sheet. Pages and errors are those of
//! `lectoscan-net`. All calls block; run them on a thread of their own.
//!
//! Built from documented facts (`docs/scanners-usb.md`), tried on an iX1600 under Linux and
//! Windows.

mod device;
#[cfg(any(test, feature = "fake"))]
pub mod fake;
pub mod link;
mod sane;
mod scanner;
#[cfg(test)]
mod tests;
#[cfg(windows)]
mod windows;
mod wire;

#[cfg(windows)]
pub use device::find_with_winusb;
pub use device::{Found, UsbPipe, find};
pub use scanner::{End, UsbScanner};
#[cfg(windows)]
pub use windows::{DriverFound, DriverPipe, find_with_driver};
pub use wire::Pipe;
