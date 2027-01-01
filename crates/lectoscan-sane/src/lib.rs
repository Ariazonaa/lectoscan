//! Scanners that are not ScanSnaps, through SANE (Linux).
//!
//! The system's own `libsane` is loaded when it is first needed; Lectoscan runs without it and
//! ships none. [`devices`] lists the scanners, [`Scanner::open`] asks one what it can do, and
//! [`Scanner::scan_each`] scans the feeder, or the glass when there is no feeder or no paper in
//! it. A device is held only while a call runs, so other programs can use it in between. In a
//! program that calls [`start`] all of it runs in a helper process.
//!
//! All calls block (a search on the network takes seconds): run them on a thread of their own.
//! Written from the SANE standard (public domain), <https://sane-project.gitlab.io/standard/>.

mod device;
#[cfg(target_os = "linux")]
mod ffi;
#[cfg(target_os = "linux")]
mod helper;
mod image;
mod options;
mod scan;
#[cfg(test)]
mod tests;

pub use device::{Constraint, Device, Failure, Format, Kind, Opt, Parameters, Unit, Value};
pub use options::Paper;
pub use scan::{Abilities, End, abilities, scan_each, scan_until};

use std::io;
use std::sync::atomic::AtomicBool;

use lectoscan_net::{Error, Page, ScanSettings, Stop};

/// Whether this system has SANE at all.
pub const SUPPORTED: bool = cfg!(target_os = "linux");

/// A scanner SANE found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// SANE's name, to open it (`airscan:e0:HP LaserJet`). It may hold an address or a serial
    /// number: for the log only with care.
    pub name: String,
    /// Maker and model, for people.
    pub label: String,
}

/// Maker and model in one line, the maker not twice.
#[cfg_attr(not(any(test, target_os = "linux")), allow(dead_code))]
fn label(vendor: &str, model: &str) -> String {
    let (vendor, model) = (vendor.trim().replace('_', " "), model.trim());
    let vendor = vendor.trim();
    let known = !vendor.is_empty() && !vendor.eq_ignore_ascii_case("noname");
    if !known || model.to_lowercase().starts_with(&vendor.to_lowercase()) {
        model.to_owned()
    } else {
        format!("{vendor} {model}").trim().to_owned()
    }
}

/// Two of the same model get SANE's name behind the label, so that one can choose.
#[cfg_attr(not(any(test, target_os = "linux")), allow(dead_code))]
fn tell_apart(mut found: Vec<Found>) -> Vec<Found> {
    let labels: Vec<String> = found.iter().map(|f| f.label.clone()).collect();
    for f in &mut found {
        if labels.iter().filter(|l| **l == f.label).count() > 1 {
            f.label = format!("{} ({})", f.label, f.name);
        }
    }
    found
}

/// Webcams and what Lectoscan itself offers to the network (AirScan) are no scanners to use.
#[cfg_attr(not(any(test, target_os = "linux")), allow(dead_code))]
fn wanted(name: &str, label: &str) -> bool {
    !name.starts_with("v4l:") && !format!("{name} {label}").contains("Lectoscan")
}

/// The scanners SANE finds, on this computer and in the network.
#[cfg(target_os = "linux")]
pub fn devices() -> Result<Vec<Found>, Error> {
    let helped = helper::used().then(helper::devices).flatten();
    helped.unwrap_or_else(direct::devices)
}

#[cfg(target_os = "linux")]
#[doc(hidden)]
pub use helper::helper_pid;
#[cfg(target_os = "linux")]
pub use helper::start;

/// Call it first in `main`; see the Linux version. There is no SANE here and no helper.
#[cfg(not(target_os = "linux"))]
pub fn start() -> bool {
    false
}

/// SANE in this process.
#[cfg(target_os = "linux")]
mod direct {
    use super::*;

    pub fn devices() -> Result<Vec<Found>, Error> {
        ffi::devices().map(tell_apart).map_err(Failure::into_error)
    }

    pub fn abilities_of(name: &str) -> Result<Abilities, Error> {
        abilities(&mut ffi::Open::new(name).map_err(Failure::into_error)?)
    }

    pub fn scan(
        name: &str,
        settings: ScanSettings,
        paper: Paper,
        stop: &Stop,
        cancel: &AtomicBool,
        on: &mut dyn FnMut(scan::Part),
    ) -> Result<End, Error> {
        let mut d = ffi::Open::new(name).map_err(Failure::into_error)?;
        scan::scan_parts(&mut d, settings, paper, stop, cancel, on)
    }
}

#[cfg(not(target_os = "linux"))]
mod direct {
    use super::*;

    pub fn abilities_of(_: &str) -> Result<Abilities, Error> {
        Err(Failure::NotInstalled.into_error())
    }

    pub fn scan(
        _: &str,
        _: ScanSettings,
        _: Paper,
        _: &Stop,
        _: &AtomicBool,
        _: &mut dyn FnMut(scan::Part),
    ) -> Result<End, Error> {
        Err(Failure::NotInstalled.into_error())
    }
}

/// The scanners SANE finds: none, this system has no SANE.
#[cfg(not(target_os = "linux"))]
pub fn devices() -> Result<Vec<Found>, Error> {
    Err(Failure::NotInstalled.into_error())
}

/// Whether an error means that `libsane` is not installed.
pub fn is_missing(e: &Error) -> bool {
    matches!(e, Error::Unreachable(e) if e.kind() == io::ErrorKind::Unsupported)
}

/// A scanner that answered once. Not held open.
#[derive(Debug, Clone)]
pub struct Scanner {
    name: String,
    abilities: Abilities,
}

impl Scanner {
    /// Asks the scanner called `name` what it can do.
    pub fn open(name: &str) -> Result<Scanner, Error> {
        let of = |abilities| Scanner {
            name: name.to_owned(),
            abilities,
        };
        #[cfg(target_os = "linux")]
        if helper::used()
            && let Some(r) = helper::abilities_of(name)
        {
            return r.map(of);
        }
        direct::abilities_of(name).map(of)
    }

    /// What it can do.
    pub fn abilities(&self) -> &Abilities {
        &self.abilities
    }

    /// Scans until the feeder is empty, or one page from the glass; see [`scan_each`].
    pub fn scan_each(
        &self,
        settings: ScanSettings,
        paper: Paper,
        cancel: &AtomicBool,
        on_page: impl FnMut(Page),
    ) -> Result<End, Error> {
        self.scan_until(settings, paper, &Stop::default(), cancel, on_page)
    }

    /// Like [`scan_each`](Self::scan_each), until the person asks for `stop`; see [`scan_until`].
    pub fn scan_until(
        &self,
        settings: ScanSettings,
        paper: Paper,
        stop: &Stop,
        cancel: &AtomicBool,
        mut on_page: impl FnMut(Page),
    ) -> Result<End, Error> {
        let on = &mut |p: scan::Part| p.hand_on(stop, &mut on_page);
        #[cfg(target_os = "linux")]
        if helper::used()
            && let Some(r) = helper::scan(&self.name, settings, paper, stop, cancel, on)
        {
            return r;
        }
        direct::scan(&self.name, settings, paper, stop, cancel, on)
    }
}
