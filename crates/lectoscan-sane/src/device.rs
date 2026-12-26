//! An open SANE device as the rest of the crate sees it; the real one is in `ffi`.

use std::io;

use lectoscan_net::Error;
use lectoscan_proto::scsi::Sense;

/// SANE's status codes that are no success.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    Unsupported,
    Cancelled,
    Busy,
    Invalid,
    /// The end of an image.
    Eof,
    Jammed,
    NoDocs,
    CoverOpen,
    Io,
    NoMemory,
    AccessDenied,
    /// A code this crate does not know.
    Unknown(i32),
    /// There is no `libsane` on this system.
    NotInstalled,
}

impl Failure {
    /// The failure behind a `SANE_Status` other than 0.
    pub fn of(status: i32) -> Failure {
        match status {
            1 => Failure::Unsupported,
            2 => Failure::Cancelled,
            3 => Failure::Busy,
            4 => Failure::Invalid,
            5 => Failure::Eof,
            6 => Failure::Jammed,
            7 => Failure::NoDocs,
            8 => Failure::CoverOpen,
            9 => Failure::Io,
            10 => Failure::NoMemory,
            11 => Failure::AccessDenied,
            n => Failure::Unknown(n),
        }
    }

    fn text(self) -> String {
        match self {
            Failure::Unsupported => "SANE: the scanner does not support this".to_owned(),
            Failure::Cancelled => "SANE: cancelled".to_owned(),
            Failure::Busy => "SANE: another program uses the scanner".to_owned(),
            Failure::Invalid => "SANE: the scanner is not there or refuses the settings".to_owned(),
            Failure::Eof => "SANE: the scanner sent no image".to_owned(),
            Failure::Jammed => "SANE: paper jam".to_owned(),
            Failure::NoDocs => "SANE: no paper in the feeder".to_owned(),
            Failure::CoverOpen => "SANE: cover open".to_owned(),
            Failure::Io => "SANE: the connection to the scanner failed".to_owned(),
            Failure::NoMemory => "SANE: not enough memory".to_owned(),
            Failure::AccessDenied => "SANE: no permission to use the scanner".to_owned(),
            Failure::Unknown(n) => format!("SANE: status {n}"),
            Failure::NotInstalled => "SANE (libsane) is not installed".to_owned(),
        }
    }

    /// The same as an error of a ScanSnap, so that the app has its words for it.
    pub fn into_error(self) -> Error {
        // the sense codes of a ScanSnap for a jam and an open cover
        let sense = |ascq| {
            Error::Scanner(Sense {
                key: 3,
                asc: 0x80,
                ascq,
                eom: false,
                info: 0,
            })
        };
        let kind = match self {
            Failure::Jammed => return sense(0x01),
            Failure::CoverOpen => return sense(0x02),
            Failure::NoDocs => return Error::FeederEmpty,
            Failure::Busy => io::ErrorKind::ResourceBusy,
            Failure::AccessDenied => io::ErrorKind::PermissionDenied,
            Failure::NotInstalled => io::ErrorKind::Unsupported,
            _ => io::ErrorKind::Other,
        };
        Error::Unreachable(io::Error::new(kind, self.text()))
    }
}

/// What an option holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Bool,
    Int,
    Fixed,
    Text,
    /// Buttons and headings: nothing to set.
    Other,
}

/// The unit of a number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unit {
    None,
    Pixel,
    Mm,
    Dpi,
    Other,
}

/// The values an option takes.
#[derive(Debug, Clone, PartialEq)]
pub enum Constraint {
    None,
    Range { min: f64, max: f64, step: f64 },
    Numbers(Vec<f64>),
    Texts(Vec<String>),
}

/// One of a device's settings.
#[derive(Debug, Clone, PartialEq)]
pub struct Opt {
    /// Its number, to set it.
    pub index: i32,
    pub name: String,
    pub kind: Kind,
    pub unit: Unit,
    /// Bytes of its value.
    pub size: usize,
    /// It is active and can be set by software.
    pub usable: bool,
    pub constraint: Constraint,
}

/// A value of an option.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Bool(bool),
    /// A whole or a fixed-point number, as the option's kind wants.
    Number(f64),
    Text(String),
}

/// How the pixels of a frame come.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Gray,
    Rgb,
    /// One colour of a scanner that reads each on its own: 0 red, 1 green, 2 blue.
    Plane(usize),
}

/// What the frame that comes looks like.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Parameters {
    pub format: Format,
    pub last_frame: bool,
    pub bytes_per_line: usize,
    pub pixels_per_line: usize,
    /// `None` when the scanner finds out while it scans.
    pub lines: Option<usize>,
    /// Bits per sample.
    pub depth: u32,
}

/// An open device.
pub trait Device {
    /// Its settings as they are now: setting one can change others.
    fn options(&mut self) -> Vec<Opt>;
    /// Sets one.
    fn set(&mut self, option: &Opt, value: &Value) -> Result<(), Failure>;
    /// A number's value now.
    fn number(&mut self, option: &Opt) -> Option<f64>;
    /// Starts the next frame.
    fn start(&mut self) -> Result<(), Failure>;
    fn parameters(&mut self) -> Result<Parameters, Failure>;
    /// Image bytes; [`Failure::Eof`] at the end of the frame.
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, Failure>;
    /// Ends the scan; also needed after the last page.
    fn cancel(&mut self);
}
