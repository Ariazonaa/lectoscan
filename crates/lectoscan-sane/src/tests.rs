//! Against a made-up device that behaves like the drivers do.

use std::sync::atomic::AtomicBool;

use image::GenericImageView as _;
use lectoscan_net::{Error, Page, ScanSettings, Stop};
use lectoscan_proto::scsi::Side;

use crate::device::{Constraint, Device, Failure, Format, Kind, Opt, Parameters, Unit, Value};
use crate::options::{Source, mode, resolution, source};
use crate::scan::{Part, scan_parts};
use crate::{
    End, Found, Paper, abilities, is_missing, label, scan_each, scan_until, tell_apart, wanted,
};

struct Fake {
    options: Vec<(Opt, Value)>,
    /// Sheets in the feeder.
    sheets: u32,
    /// What happens after so many images instead of the next.
    fails: Option<(u32, Failure)>,
    images: u32,
    params: Vec<Parameters>,
    frame: usize,
    left: Vec<u8>,
    cancelled: u32,
}

fn texts(name: &str, t: &[&str]) -> (Opt, Value) {
    let list: Vec<String> = t.iter().map(|t| (*t).to_owned()).collect();
    let first = Value::Text(list[0].clone());
    (
        opt(name, Kind::Text, Unit::None, Constraint::Texts(list)),
        first,
    )
}

fn range(name: &str, unit: Unit, max: f64) -> (Opt, Value) {
    let c = Constraint::Range {
        min: 0.0,
        max,
        step: 0.0,
    };
    (opt(name, Kind::Fixed, unit, c), Value::Number(max))
}

fn opt(name: &str, kind: Kind, unit: Unit, constraint: Constraint) -> Opt {
    Opt {
        index: 0,
        name: name.to_owned(),
        kind,
        unit,
        size: 64,
        usable: true,
        constraint,
    }
}

const RGB: Parameters = Parameters {
    format: Format::Rgb,
    last_frame: true,
    bytes_per_line: 13,
    pixels_per_line: 4,
    lines: Some(3),
    depth: 8,
};

fn fake(options: Vec<(Opt, Value)>, sheets: u32) -> Fake {
    let mut options = options;
    for (i, (o, _)) in options.iter_mut().enumerate() {
        o.index = i as i32 + 1;
    }
    Fake {
        options,
        sheets,
        fails: None,
        images: 0,
        params: vec![RGB],
        frame: 0,
        left: Vec::new(),
        cancelled: 0,
    }
}

impl Fake {
    fn value(&self, name: &str) -> &Value {
        &self.options.iter().find(|(o, _)| o.name == name).unwrap().1
    }
    fn chosen(&self) -> String {
        match self.options.iter().find(|(o, _)| o.name == "source") {
            Some((_, Value::Text(t))) => t.clone(),
            _ => "Flatbed".to_owned(),
        }
    }
}

impl Device for Fake {
    fn options(&mut self) -> Vec<Opt> {
        self.options.iter().map(|(o, _)| o.clone()).collect()
    }
    fn set(&mut self, option: &Opt, value: &Value) -> Result<(), Failure> {
        let (o, v) = &mut self.options[option.index as usize - 1];
        if let (Constraint::Numbers(n), Value::Number(w)) = (&o.constraint, value)
            && !n.contains(w)
        {
            return Err(Failure::Invalid);
        }
        *v = value.clone();
        Ok(())
    }
    fn number(&mut self, option: &Opt) -> Option<f64> {
        match &self.options[option.index as usize - 1].1 {
            Value::Number(n) => Some(*n),
            _ => None,
        }
    }
    fn start(&mut self) -> Result<(), Failure> {
        if self.frame > 0 {
            // the next colour of the same page
        } else {
            if let Some((n, f)) = self.fails
                && self.images == n
            {
                return Err(f);
            }
            let source = self.chosen();
            if source != "Flatbed" {
                let sides = if source.contains("Duplex") { 2 } else { 1 };
                if self.images >= self.sheets * sides {
                    return Err(Failure::NoDocs);
                }
            }
            self.images += 1;
        }
        let p = self.params[self.frame];
        let lines = p.lines.unwrap_or(3);
        self.left = (0..lines.min(3) * p.bytes_per_line)
            .map(|i| (i % p.bytes_per_line) as u8 * 10 + self.frame as u8)
            .collect();
        Ok(())
    }
    fn parameters(&mut self) -> Result<Parameters, Failure> {
        Ok(self.params[self.frame])
    }
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, Failure> {
        if self.left.is_empty() {
            self.frame = (self.frame + 1) % self.params.len();
            return Err(Failure::Eof);
        }
        // in small pieces, as from a slow cable
        let n = self.left.len().min(buf.len()).min(5);
        buf[..n].copy_from_slice(&self.left[..n]);
        self.left.drain(..n);
        Ok(n)
    }
    fn cancel(&mut self) {
        self.cancelled += 1;
        self.frame = 0;
    }
}

fn mfp(sheets: u32) -> Fake {
    fake(
        vec![
            texts("source", &["Flatbed", "ADF", "ADF Duplex"]),
            texts("mode", &["Lineart", "Gray", "Color"]),
            (
                opt(
                    "resolution",
                    Kind::Int,
                    Unit::Dpi,
                    Constraint::Numbers(vec![75.0, 100.0, 200.0, 300.0, 600.0]),
                ),
                Value::Number(75.0),
            ),
            range("tl-x", Unit::Mm, 215.0),
            range("tl-y", Unit::Mm, 355.0),
            range("br-x", Unit::Mm, 215.0),
            range("br-y", Unit::Mm, 355.0),
        ],
        sheets,
    )
}

fn go(d: &mut Fake, s: ScanSettings) -> (Result<End, Error>, Vec<Page>) {
    let mut pages = Vec::new();
    let end = scan_each(d, s, Paper::A4, &AtomicBool::new(false), &mut |p| {
        pages.push(p)
    });
    (end, pages)
}

#[test]
fn both_sides_of_every_sheet_come_from_the_feeder() {
    let mut d = mfp(2);
    let a = abilities(&mut d).unwrap();
    assert!(a.feeder && a.glass && a.both_sides);
    let (end, pages) = go(&mut d, ScanSettings::DEFAULT);
    assert_eq!(end.unwrap(), End::FeederEmpty);
    let got: Vec<_> = pages.iter().map(|p| (p.sheet, p.side)).collect();
    use Side::{Back, Front};
    assert_eq!(got, [(1, Front), (1, Back), (2, Front), (2, Back)]);
    assert_eq!(d.value("source"), &Value::Text("ADF Duplex".into()));
    assert_eq!(d.value("mode"), &Value::Text("Color".into()));
    assert_eq!(d.value("resolution"), &Value::Number(300.0));
    assert_eq!(d.value("tl-x"), &Value::Number(0.0));
    assert_eq!(d.value("br-x"), &Value::Number(210.0));
    assert_eq!(d.value("br-y"), &Value::Number(297.0));
    assert_eq!(d.cancelled, 1, "ended for the driver too");
}

#[test]
fn an_empty_feeder_gives_the_page_on_the_glass() {
    let mut d = mfp(0);
    let (end, pages) = go(&mut d, ScanSettings::DEFAULT);
    assert_eq!(end.unwrap(), End::Glass);
    assert_eq!(pages.len(), 1);
    assert_eq!(d.value("source"), &Value::Text("Flatbed".into()));
    // after pages from the feeder the glass is not scanned
    let mut d = mfp(1);
    let (_, pages) = go(
        &mut d,
        ScanSettings {
            duplex: false,
            ..ScanSettings::DEFAULT
        },
    );
    assert_eq!(pages.len(), 1);
    assert_eq!(d.value("source"), &Value::Text("ADF".into()));
}

#[test]
fn a_scanner_with_a_feeder_only_says_that_it_is_empty() {
    let mut d = fake(
        vec![texts("source", &["ADF Front", "ADF Back", "ADF Duplex"])],
        0,
    );
    let (end, pages) = go(&mut d, ScanSettings::DEFAULT);
    assert!(matches!(end, Err(Error::FeederEmpty)));
    assert!(pages.is_empty());
    // only both sides at once: the backs are dropped when nobody wants them
    let mut d = fake(vec![texts("source", &["ADF Duplex"])], 2);
    let one = ScanSettings {
        duplex: false,
        ..ScanSettings::DEFAULT
    };
    let (end, pages) = go(&mut d, one);
    assert_eq!(end.unwrap(), End::FeederEmpty);
    assert_eq!(pages.iter().map(|p| p.sheet).collect::<Vec<_>>(), [1, 2]);
}

#[test]
fn a_jam_keeps_the_pages_before_it() {
    let mut d = mfp(5);
    d.fails = Some((2, Failure::Jammed));
    let (end, pages) = go(&mut d, ScanSettings::DEFAULT);
    assert!(matches!(end, Err(Error::Scanner(s)) if s.is_paper_jam()));
    assert_eq!(pages.len(), 2);
    assert_eq!(d.cancelled, 1);
    assert!(matches!(Failure::CoverOpen.into_error(), Error::Scanner(s) if s.is_cover_open()));
}

#[test]
fn stopping_ends_before_the_next_sheet() {
    let mut d = mfp(5);
    let stop = AtomicBool::new(false);
    let mut n = 0;
    let end = scan_each(&mut d, ScanSettings::DEFAULT, Paper::A4, &stop, &mut |_| {
        n += 1;
        stop.store(true, std::sync::atomic::Ordering::SeqCst);
    });
    assert_eq!((end.unwrap(), n), (End::Cancelled, 1));
}

#[test]
fn the_person_stops_and_the_sheet_is_finished() {
    let mut d = mfp(5);
    let (stop, never) = (Stop::default(), AtomicBool::new(false));
    let mut sides = Vec::new();
    let page = &mut |p: Page| {
        stop.ask();
        sides.push((p.sheet, p.side));
    };
    let end = scan_until(
        &mut d,
        ScanSettings::DEFAULT,
        Paper::A4,
        &stop,
        &never,
        page,
    );
    assert_eq!(end.unwrap(), End::Cancelled);
    assert_eq!(
        sides,
        [(1, Side::Front), (1, Side::Back)],
        "its back comes too"
    );
    assert_eq!((d.images, d.cancelled), (2, 1));
    // the glass is not scanned in place of an empty feeder either
    let mut d = mfp(0);
    let stop = Stop::default();
    stop.ask();
    let none = &mut |_: Page| panic!("a page");
    let end = scan_until(
        &mut d,
        ScanSettings::DEFAULT,
        Paper::A4,
        &stop,
        &never,
        none,
    );
    assert_eq!((end.unwrap(), d.images), (End::Cancelled, 0));
}

#[test]
fn a_scan_nobody_waits_for_ends_in_the_middle_of_a_page() {
    let mut d = mfp(5);
    let (stop, gone) = (Stop::default(), AtomicBool::new(false));
    let mut reads = 0;
    let end = scan_parts(
        &mut d,
        ScanSettings::DEFAULT,
        Paper::A4,
        &stop,
        &gone,
        &mut |p| {
            assert!(matches!(p, Part::Reading), "a page");
            reads += 1;
            if reads == 2 {
                gone.store(true, std::sync::atomic::Ordering::SeqCst);
            }
        },
    );
    assert_eq!((end.unwrap(), reads), (End::Cancelled, 2));
    assert_eq!(d.cancelled, 1, "the driver lets go of the sheet");
}

#[test]
fn both_sides_as_a_setting_of_its_own() {
    // epson2 has a list, others a switch
    for (o, on) in [
        (
            texts("adf-mode", &["Simplex", "Duplex"]),
            Value::Text("Duplex".into()),
        ),
        (
            texts("adf_mode", &["Simplex", "Duplex"]),
            Value::Text("Duplex".into()),
        ),
        (
            (
                opt("duplex", Kind::Bool, Unit::None, Constraint::None),
                Value::Bool(false),
            ),
            Value::Bool(true),
        ),
    ] {
        let name = o.0.name.clone();
        let mut d = fake(
            vec![
                texts("source", &["Flatbed", "Automatic Document Feeder"]),
                o,
            ],
            2,
        );
        assert!(abilities(&mut d).unwrap().both_sides);
        let (_, pages) = go(&mut d, ScanSettings::DEFAULT);
        assert_eq!(d.value(&name), &on);
        assert_eq!(pages[1].side, Side::Back);
    }
}

#[test]
fn a_page_is_brought_to_the_resolution_asked_for() {
    let mut d = mfp(1);
    let s = ScanSettings {
        dpi: 150,
        duplex: false,
        ..ScanSettings::DEFAULT
    };
    let (_, pages) = go(&mut d, s);
    // scanned at 200, 4 x 3 pixels
    assert_eq!((pages[0].width, pages[0].height), (3, 2));
    let list = Constraint::Numbers(vec![75.0, 200.0, 300.0]);
    assert_eq!(resolution(&list, 150.0), 200.0);
    assert_eq!(resolution(&list, 600.0), 300.0);
    let steps = Constraint::Range {
        min: 50.0,
        max: 1200.0,
        step: 50.0,
    };
    assert_eq!(resolution(&steps, 300.0), 300.0);
    assert_eq!(resolution(&steps, 310.0), 350.0);
    assert_eq!(resolution(&steps, 2400.0), 1200.0);
}

fn colours(params: Vec<Parameters>) -> image::DynamicImage {
    let mut d = fake(Vec::new(), 0);
    d.params = params;
    let (end, pages) = go(&mut d, ScanSettings::DEFAULT);
    assert_eq!(end.unwrap(), End::Glass);
    image::load_from_memory(&pages[0].jpeg).unwrap()
}

#[test]
fn every_kind_of_image_becomes_a_page() {
    // padding at the end of the line, and a length the scanner does not know before
    assert_eq!(
        colours(vec![Parameters { lines: None, ..RGB }]).dimensions(),
        (4, 3)
    );
    let grey = Parameters {
        format: Format::Gray,
        bytes_per_line: 4,
        ..RGB
    };
    assert_eq!(colours(vec![grey]).dimensions(), (4, 3));
    let deep = Parameters {
        bytes_per_line: 8,
        depth: 16,
        ..grey
    };
    assert_eq!(colours(vec![deep]).dimensions(), (4, 3));
    let lines = Parameters {
        bytes_per_line: 1,
        depth: 1,
        ..grey
    };
    let p = colours(vec![lines]).to_luma8();
    assert!(p.pixels().all(|p| p.0[0] > 240), "0 is white");
    let plane = |k, last_frame| Parameters {
        format: Format::Plane(k),
        last_frame,
        ..grey
    };
    let three = vec![plane(0, false), plane(1, false), plane(2, true)];
    assert_eq!(colours(three).dimensions(), (4, 3));
}

#[test]
fn nonsense_from_a_driver_is_an_error() {
    for bad in [
        Parameters {
            bytes_per_line: 0,
            ..RGB
        },
        Parameters {
            lines: Some(usize::MAX / 2),
            ..RGB
        },
        Parameters {
            pixels_per_line: 400,
            ..RGB
        },
        Parameters {
            pixels_per_line: 0,
            ..RGB
        },
        Parameters {
            lines: Some(0),
            ..RGB
        },
        Parameters { depth: 5, ..RGB },
        Parameters {
            format: Format::Plane(0),
            last_frame: false,
            ..RGB
        },
    ] {
        let mut d = fake(Vec::new(), 0);
        d.params = vec![bad];
        let (end, pages) = go(&mut d, ScanSettings::DEFAULT);
        assert!(end.is_err() && pages.is_empty(), "{bad:?}");
    }
}

#[test]
fn sources_and_modes_by_the_names_drivers_use() {
    let duplex = Some(Source::Feeder { duplex: true });
    let front = Some(Source::Feeder { duplex: false });
    for (name, is) in [
        ("Flatbed", Some(Source::Glass)),
        ("FlatBed", Some(Source::Glass)),
        ("FB", Some(Source::Glass)),
        ("Automatic Document Feeder", front),
        ("Automatic Document Feeder(left aligned)", front),
        ("Automatic Document Feeder(left aligned,Duplex)", duplex),
        ("ADF", front),
        ("ADF Front", front),
        ("ADF Back", None),
        ("ADF Duplex", duplex),
        ("Simplex", front),
        ("Duplex", duplex),
        ("Transparency Unit", None),
        ("Negative Film", None),
        ("Card Duplex", None),
    ] {
        assert_eq!(source(name), is, "{name}");
    }
    let list = |l: &[&str]| l.iter().map(|t| (*t).to_owned()).collect::<Vec<_>>();
    for (names, best) in [
        (
            &["Black & White", "True Gray", "24bit Color[Fast]"][..],
            "24bit Color[Fast]",
        ),
        (&["Lineart", "Gray"][..], "Gray"),
    ] {
        assert_eq!(mode(&list(names)).unwrap(), best);
    }
}

#[test]
fn names_for_people() {
    assert_eq!(
        label("Hewlett-Packard", "OfficeJet_8600"),
        "Hewlett-Packard OfficeJet_8600"
    );
    assert_eq!(label("HP", "HP LaserJet M28w"), "HP LaserJet M28w");
    assert_eq!(label("Noname", "frontend-tester"), "frontend-tester");
    assert!(!wanted("v4l:/dev/video0", "Noname Camera"));
    assert!(!wanted(
        "airscan:e0:ScanSnap iX1600 (Lectoscan)",
        "eSCL ScanSnap"
    ));
    assert!(wanted("epson2:net:192.0.2.7", "Epson WF"));
    assert!(is_missing(&Failure::NotInstalled.into_error()));
    assert!(!is_missing(&Failure::Io.into_error()));
}

#[test]
fn two_of_one_model_can_be_told_apart() {
    let f = |name: &str, label: &str| Found {
        name: name.into(),
        label: label.into(),
    };
    let list = tell_apart(vec![f("a:1", "X 1"), f("a:2", "X 1"), f("b", "Y")]);
    let labels: Vec<_> = list.iter().map(|f| f.label.as_str()).collect();
    assert_eq!(labels, ["X 1 (a:1)", "X 1 (a:2)", "Y"]);
}
