//! One way to use every scanner. A [`Link`] is an open connection: to a ScanSnap over Wi-Fi or
//! USB, or to a scanner of another maker ([`Other`]). Its [`Abilities`] say what it can do; whoever
//! uses it asks those, not which kind of scanner it is.
//!
//! A new way to reach other makers' scanners implements [`Other`] and changes nothing else here.

mod abilities;
mod airscan;
mod link;
mod sane;

pub use abilities::{Abilities, Background};
pub use airscan::AirScanLink;
pub use link::{Link, OnPage, Other, Releasing, Scanning, Telling};
pub use sane::SaneLink;
