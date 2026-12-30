//! Network scanners of any maker through eSCL, the protocol behind AirScan: no driver, on every
//! system.
//!
//! [`find`] lists the scanners on the local network, [`Scanner::open`] asks one what it can do and
//! [`Scanner::scan_each`] scans its feeder, or the glass when there is none or it is empty.
//! Written from the public descriptions named in `docs/scanners-other-brands.md` and tried with
//! Lectoscan's own eSCL server, with AirSane and with OpenPrinting's simulator (models of an HP, a
//! Kyocera and a Xerox device); not with a real scanner yet.

mod caps;
#[cfg(feature = "fake")]
pub mod fake;
mod find;
mod http;
mod scan;

pub use caps::{Capabilities, Input, Resolutions};
pub use find::{Found, at, find, is_address};
pub use scan::{Area, Scanner, Source};
