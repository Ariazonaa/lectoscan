//! The scan itself.

use std::sync::atomic::{AtomicBool, Ordering};

use lectoscan_net::{Error, MAX_SHEETS, Page, ScanSettings};
use lectoscan_proto::scsi::Side;

use crate::device::{Device, Failure};
use crate::image;
use crate::options::{Paper, Source, Sources, prepare};

/// What a scanner can do.
#[cfg_attr(target_os = "linux", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Abilities {
    /// It has a feeder.
    pub feeder: bool,
    /// It has a glass.
    pub glass: bool,
    /// Its feeder reads both sides.
    pub both_sides: bool,
}

/// Asks an open device what it can do.
pub fn abilities(d: &mut dyn Device) -> Result<Abilities, Error> {
    let s = Sources::of(d);
    Ok(Abilities {
        feeder: s.feeder() || (s.fixed && s.switch),
        glass: s.glass.is_some() || (s.fixed && !s.switch),
        both_sides: s.both_sides(),
    })
}

/// Why a scan ended without an error.
#[cfg_attr(target_os = "linux", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    /// All sheets are read.
    FeederEmpty,
    /// One page from the glass.
    Glass,
    /// The caller stopped it.
    Cancelled,
}

/// Scans the feeder until it is empty; without paper in it, or without a feeder, one page from
/// the glass. Pages come in colour at the wanted resolution, whatever the scanner has.
pub fn scan_each(
    d: &mut dyn Device,
    settings: ScanSettings,
    paper: Paper,
    cancel: &AtomicBool,
    on_page: &mut dyn FnMut(Page),
) -> Result<End, Error> {
    let sources = Sources::of(d);
    let order = sources.order(settings.duplex);
    for (i, source) in order.iter().enumerate() {
        let real = prepare(d, &sources, *source, settings.dpi, paper)?;
        let done = run(d, *source, &sources, real, settings, cancel, on_page);
        d.cancel();
        match done {
            // nothing in the feeder: the glass is next
            Err(Error::FeederEmpty) if i + 1 < order.len() => continue,
            done => return done,
        }
    }
    Err(Error::FeederEmpty)
}

fn run(
    d: &mut dyn Device,
    source: Source,
    sources: &Sources,
    real: f64,
    settings: ScanSettings,
    cancel: &AtomicBool,
    on_page: &mut dyn FnMut(Page),
) -> Result<End, Error> {
    let backs = sources.brings_backs(source);
    let sides = if backs { 2 } else { 1 };
    for nr in 0..MAX_SHEETS * sides {
        if cancel.load(Ordering::SeqCst) {
            return Ok(End::Cancelled);
        }
        match d.start() {
            Ok(()) => (),
            Err(Failure::NoDocs) if nr > 0 => return Ok(End::FeederEmpty),
            Err(e) => return Err(e.into_error()),
        }
        let back = backs && nr % 2 == 1;
        let img = image::read(d)?;
        if !back || settings.duplex {
            let (jpeg, width, height) = image::jpeg(img, real, settings.dpi)?;
            on_page(Page {
                side: if back { Side::Back } else { Side::Front },
                sheet: nr / sides + 1,
                jpeg,
                width,
                height,
            });
        }
        if source == Source::Glass {
            return Ok(End::Glass);
        }
    }
    Err(Error::Protocol(
        "SANE: the feeder does not get empty".into(),
    ))
}
