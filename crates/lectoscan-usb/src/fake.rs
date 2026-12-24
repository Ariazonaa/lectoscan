//! A simulated scanner behind [`Pipe`], and the tests against it. It keeps to the order of the
//! transfers strictly: anything out of turn is a timeout, as on a real one.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::io;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use lectoscan_net::{Error, Page, ScanSettings};
use lectoscan_proto::classic::usb_model;
use lectoscan_proto::scsi::Side;

use crate::wire::Pipe;
use crate::{End, UsbScanner};

type Sense = (u8, u8, u8);
const EMPTY: Sense = (3, 0x80, 0x03);
const JAM: Sense = (3, 0x80, 0x01);
const DOUBLE: Sense = (3, 0x80, 0x07);
const NOT_YET: Sense = (3, 0x80, 0x13);
const INVALID: Sense = (5, 0x26, 0x00);
const ATTENTION: Sense = (6, 0x00, 0x00);

/// Lines of the front and the back of a sheet.
type Sheet = (usize, usize);

#[derive(Default)]
struct State {
    sheets: VecDeque<Sheet>,
    /// Fills short reads up to the length asked for.
    fills: bool,
    /// Reports the end of the paper with the first side that is read to its end.
    ends_early: bool,
    /// Answers to give instead of doing a command: opcode, how many times to pass, sense.
    faults: Vec<(u8, usize, Sense)>,
    /// Loses this many bytes of the first image read.
    loses: usize,
    /// Never answers this opcode.
    silent: Option<u8>,

    /// Opcodes seen, READ of an image as 0x28 and of its size as 0x80.
    log: Vec<u8>,
    /// Parameters of the last MODE SELECT for double feeds.
    double_feed: Option<u8>,
    windows: Vec<u8>,
    expects: usize,
    command: Vec<u8>,
    replies: VecDeque<Vec<u8>>,
    sense: [u8; 18],
    width: usize,
    /// What is left of each side.
    image: [Vec<u8>; 2],
    sides: usize,
    /// Bytes asked for of each side.
    taken: [usize; 2],
}

#[derive(Clone, Default)]
struct Fake(Rc<RefCell<State>>);

fn sense(s: Sense) -> [u8; 18] {
    let mut b = [0u8; 18];
    (b[0], b[2], b[7], b[12], b[13]) = (0xf0, s.0, 10, s.1, s.2);
    b
}

impl State {
    fn answer(&mut self, data: Option<Vec<u8>>, status: u8) {
        self.replies.extend(data);
        let mut s = vec![0u8; 13];
        (s[0], s[9]) = (0x53, status);
        self.replies.push_back(s);
    }

    fn refuse(&mut self, s: Sense, reads: bool) {
        self.sense = sense(s);
        // a read still has its data part
        self.answer(reads.then(Vec::new), 2);
    }

    fn run(&mut self, out: &[u8]) {
        let c = std::mem::take(&mut self.command);
        let op = c[0];
        let size = op == 0x28 && c[2] == 0x80;
        let reads = matches!(op, 0x12 | 0xc2 | 0x28);
        if op != 0x03 {
            self.log.push(if size { 0x80 } else { op });
        }
        if self.silent == Some(op) {
            return;
        }
        if op != 0x03
            && let Some(i) = self.faults.iter().position(|f| f.0 == op)
        {
            if self.faults[i].1 == 0 {
                let f = self.faults.remove(i);
                return self.refuse(f.2, reads);
            }
            self.faults[i].1 -= 1;
        }
        match op {
            0x03 => {
                let s = self.sense;
                self.answer(Some(s.to_vec()), 0);
            }
            0x12 if c[1] == 0 => {
                let mut d = vec![b' '; 96];
                d[8..15].copy_from_slice(b"FUJITSU");
                d[16..31].copy_from_slice(b"ScanSnap iX1600");
                d[32..36].copy_from_slice(b"0A00");
                self.answer(Some(d), 0);
            }
            0x12 => {
                let mut d = vec![0u8; 0x8b];
                d[0x05..0x09].copy_from_slice(&[0, 75, 0, 75]);
                d[0x0a..0x0e].copy_from_slice(&[2, 88, 2, 88]);
                d[0x14..0x18].copy_from_slice(&82u32.to_be_bytes());
                d[0x18..0x1c].copy_from_slice(&1200u32.to_be_bytes());
                (d[0x1c], d[0x20], d[0x21], d[0x31]) = (0x80, 0x90, 0x08, 0x02);
                d[0x57] = 0x01;
                self.answer(Some(d), 0);
            }
            0xc2 => {
                let mut d = vec![0u8; 12];
                d[3] = if self.sheets.is_empty() { 0x80 } else { 0 };
                self.answer(Some(d), 0);
            }
            0x15 => {
                if out[4] == 0x38 {
                    self.double_feed = Some(out[6]);
                }
                self.answer(None, 0);
            }
            0x24 => {
                self.windows = out.to_vec();
                let dpi = usize::from(u16::from_be_bytes([out[10], out[11]]));
                let units = u32::from_be_bytes([out[22], out[23], out[24], out[25]]) as usize;
                self.width = units * dpi / 1200;
                self.answer(None, 0);
            }
            0x31 => match self.sheets.pop_front() {
                None => self.refuse(EMPTY, false),
                Some((front, back)) => {
                    self.taken = [0, 0];
                    self.image = [self.draw(front, 0), self.draw(back, 1)];
                    self.answer(None, 0);
                }
            },
            0x1b => {
                self.sides = out.len();
                self.answer(None, 0);
            }
            0x28 if size => {
                let mut d = vec![0u8; 32];
                d[..4].copy_from_slice(&(self.width as u32).to_be_bytes());
                // the window's length: it does not know the paper's yet
                d[4..8].copy_from_slice(&(self.window_lines() as u32).to_be_bytes());
                self.answer(Some(d), 0);
            }
            0x28 => self.read_image(&c),
            _ => self.answer(None, 0),
        }
    }

    fn window_lines(&self) -> usize {
        let dpi = u32::from(u16::from_be_bytes([self.windows[10], self.windows[11]]));
        let units = u32::from_be_bytes(self.windows[26..30].try_into().unwrap());
        (units * dpi / 1200) as usize
    }

    /// Inverted: the front red with a black last line, the back blue.
    fn draw(&self, lines: usize, side: usize) -> Vec<u8> {
        let color: [u8; 3] = [[0x20, 0xe0, 0xe0], [0xe0, 0xe0, 0x20]][side];
        let mut b = color.repeat(self.width * lines);
        if side == 0 {
            let from = b.len().saturating_sub(self.width * 3 * 16);
            b[from..].fill(0xff);
        }
        b
    }

    fn read_image(&mut self, c: &[u8]) {
        let asked = u32::from_be_bytes([0, c[6], c[7], c[8]]) as usize;
        let side = usize::from(c[5] == 0x80);
        assert!(side < self.sides, "side not scanned");
        self.taken[side] += asked;
        let room = self.width * 3 * self.window_lines();
        assert!(self.taken[side] <= room, "asked for more than the image");
        let rest = &mut self.image[side];
        let n = asked.min(rest.len());
        let mut data: Vec<u8> = rest.drain(..n).collect();
        data.truncate(n - self.loses.min(n));
        self.loses = 0;
        if n == asked {
            return self.answer(Some(data), 0);
        }
        self.sense = sense((0, 0, 0));
        self.sense[2] |= 0x20;
        self.sense[3..7].copy_from_slice(&((asked - n) as u32).to_be_bytes());
        if self.ends_early || self.image[..self.sides].iter().all(Vec::is_empty) {
            self.sense[2] |= 0x40;
        }
        if self.fills {
            data.resize(asked, 0x55);
        }
        self.answer(Some(data), 2);
    }
}

impl Pipe for Fake {
    fn write(&mut self, data: &[u8], _: Duration) -> io::Result<()> {
        let mut s = self.0.borrow_mut();
        assert!(
            s.replies.is_empty(),
            "command before the last answer was read"
        );
        if s.expects > 0 {
            assert_eq!(data.len(), s.expects, "parameters of another length");
            s.expects = 0;
            s.run(data);
            return Ok(());
        }
        assert_eq!((data.len(), data[0]), (31, 0x43), "no command envelope");
        let c = data[19..].to_vec();
        s.expects = match c[0] {
            0x15 | 0x1b | 0x1d => c[4].into(),
            0x24 | 0x2a => u32::from_be_bytes([0, c[6], c[7], c[8]]) as usize,
            _ => 0,
        };
        s.command = c;
        if s.expects == 0 {
            s.run(&[]);
        }
        Ok(())
    }

    fn read(&mut self, len: usize, _: Duration) -> io::Result<Vec<u8>> {
        let mut s = self.0.borrow_mut();
        let d = s.replies.pop_front().ok_or(io::ErrorKind::TimedOut)?;
        assert!(d.len() <= len);
        Ok(d)
    }
}

const SETTINGS: ScanSettings = ScanSettings {
    color: true,
    dpi: 150,
    duplex: true,
    double_feed: true,
};

fn open(state: State) -> (Fake, UsbScanner<Fake>) {
    open_as(state, 0x1632)
}

fn open_as(state: State, product: u16) -> (Fake, UsbScanner<Fake>) {
    let fake = Fake(Rc::new(RefCell::new(state)));
    let model = usb_model(0x04c5, product).unwrap();
    let mut scanner = UsbScanner::with_pipe(fake.clone(), model).unwrap();
    scanner.hurry();
    fake.0.borrow_mut().log.clear();
    (fake, scanner)
}

fn with(sheets: &[Sheet]) -> State {
    State {
        sheets: sheets.iter().copied().collect(),
        ..State::default()
    }
}

fn scan(s: &mut UsbScanner<Fake>, settings: ScanSettings) -> (Vec<Page>, Result<End, Error>) {
    let mut pages = Vec::new();
    let end = s.scan_each(settings, &AtomicBool::new(false), |p| pages.push(p));
    (pages, end)
}

fn pixel(p: &Page, x: u32, y: u32) -> [u8; 3] {
    let i = image::load_from_memory(&p.jpeg).unwrap().to_rgb8();
    assert_eq!((i.width(), i.height()), (p.width, p.height));
    i.get_pixel(x, y).0
}

fn near(a: [u8; 3], b: [u8; 3]) -> bool {
    a.iter().zip(b).all(|(&a, b)| a.abs_diff(b) < 12)
}

#[test]
fn reads_every_sheet_with_both_sides_and_the_right_colours() {
    // the first sheet needs several reads, front and back of different length
    let (_, mut s) = open(with(&[(1700, 1690), (40, 40)]));
    assert_eq!(s.device().product, "ScanSnap iX1600");
    let (pages, end) = scan(&mut s, SETTINGS);
    assert_eq!(end.unwrap(), End::FeederEmpty);
    let got: Vec<_> = pages.iter().map(|p| (p.sheet, p.side, p.height)).collect();
    assert_eq!(
        got,
        [
            (1, Side::Front, 1700),
            (1, Side::Back, 1690),
            (2, Side::Front, 40),
            (2, Side::Back, 40)
        ]
    );
    assert!(near(pixel(&pages[0], 5, 5), [0xdf, 0x1f, 0x1f]));
    assert!(near(pixel(&pages[0], 5, 1698), [0, 0, 0]), "last lines");
    assert!(near(pixel(&pages[1], 5, 1685), [0x1f, 0x1f, 0xdf]));
    assert!(s.warnings().is_empty());
}

#[test]
fn filled_up_reads_do_not_become_image() {
    let mut state = with(&[(700, 300)]);
    state.fills = true;
    let (_, mut s) = open(state);
    let (pages, end) = scan(&mut s, SETTINGS);
    end.unwrap();
    assert_eq!((pages[0].height, pages[1].height), (700, 300));
}

#[test]
fn a_side_that_ends_first_does_not_cut_the_other() {
    for sheet in [(10, 1500), (1500, 10), (900, 1500)] {
        let mut state = with(&[sheet]);
        state.ends_early = true;
        let (_, mut s) = open(state);
        let (pages, end) = scan(&mut s, SETTINGS);
        end.unwrap();
        let got = (pages[0].height as usize, pages[1].height as usize);
        assert_eq!(got, sheet);
    }
}

#[test]
fn a_sheet_as_long_as_the_window_ends_without_a_remark() {
    let (_, mut s) = open(with(&[(2228, 2228)]));
    let (pages, end) = scan(&mut s, SETTINGS);
    end.unwrap();
    assert_eq!((pages[0].height, pages[1].height), (2228, 2228));
}

#[test]
fn simplex_asks_for_the_front_only() {
    let (fake, mut s) = open(with(&[(30, 30)]));
    let settings = ScanSettings {
        duplex: false,
        ..SETTINGS
    };
    let (pages, end) = scan(&mut s, settings);
    end.unwrap();
    assert_eq!(pages.len(), 1);
    assert_eq!(fake.0.borrow().windows.len(), 72);
}

#[test]
fn the_order_of_the_commands() {
    let (fake, mut s) = open(with(&[(10, 10)]));
    scan(&mut s, SETTINGS).1.unwrap();
    assert_eq!(
        fake.0.borrow().log,
        [
            0xc2, 0x15, 0x15, 0x15, 0x24, 0x2a, 0xf1, // settings, lamp
            0x31, 0x00, 0x1b, 0x80, 0x80, 0xf1, 0x28, 0xf1, 0x28, // the sheet
            0x31, // none left
        ]
    );
}

#[test]
fn the_ix500_gets_its_extra_settings() {
    let (fake, mut s) = open_as(with(&[(10, 10)]), 0x132b);
    scan(&mut s, SETTINGS).1.unwrap();
    let log = fake.0.borrow().log.clone();
    assert_eq!(log[1], 0x1d);
    assert_eq!(log.iter().filter(|&&c| c == 0x2a).count(), 2);
    assert!(
        !log.contains(&0x00),
        "must not be asked whether it is ready"
    );
}

#[test]
fn an_empty_feeder_starts_nothing() {
    let (fake, mut s) = open(with(&[]));
    let (pages, end) = scan(&mut s, SETTINGS);
    assert!(matches!(end, Err(Error::FeederEmpty)) && pages.is_empty());
    assert_eq!(fake.0.borrow().log, [0xc2]);
}

#[test]
fn a_jam_keeps_the_sheets_before_it_and_stops_the_scan() {
    for op in [0x31, 0x28] {
        let mut state = with(&[(10, 10), (10, 10)]);
        // the second feed, or the first image read of the second sheet (four reads before it)
        state.faults = vec![(op, if op == 0x31 { 1 } else { 6 }, JAM)];
        let (fake, mut s) = open(state);
        let (pages, end) = scan(&mut s, SETTINGS);
        assert!(matches!(end, Err(Error::Scanner(s)) if s.is_paper_jam()));
        assert_eq!(pages.len(), 2, "{op:02x}");
        assert_eq!(fake.0.borrow().log.last(), Some(&0xf1));
        // and the next scan works
        fake.0.borrow_mut().sheets = [(10, 10)].into();
        assert_eq!(scan(&mut s, SETTINGS).0.len(), 2);
    }
}

#[test]
fn wifi_left_on_is_said_in_words() {
    let mut state = with(&[(10, 10)]);
    state.faults = vec![(0x31, 0, (3, 0x80, 0x33))];
    let (_, mut s) = open(state);
    let (pages, end) = scan(&mut s, SETTINGS);
    assert!(pages.is_empty());
    assert!(end.unwrap_err().to_string().contains("Wi-Fi"));
}

#[test]
fn a_double_feed_is_an_error_and_its_sheet_is_not_handed_on() {
    let mut state = with(&[(10, 10)]);
    state.faults = vec![(0x28, 3, DOUBLE)];
    let (fake, mut s) = open(state);
    let (pages, end) = scan(&mut s, SETTINGS);
    assert!(matches!(end, Err(Error::Scanner(s)) if s.is_double_feed()));
    assert!(pages.is_empty());
    assert_eq!(fake.0.borrow().double_feed, Some(0x90));
}

#[test]
fn no_scan_without_the_double_feed_detection_asked_for() {
    let refused = || {
        let mut state = with(&[(10, 10)]);
        state.faults = vec![(0x15, 2, INVALID)]; // the third MODE SELECT
        open(state).1
    };
    let (pages, end) = scan(&mut refused(), SETTINGS);
    assert!(matches!(end, Err(Error::Scanner(_))) && pages.is_empty());
    // not asked for: a warning
    let mut s = refused();
    let settings = ScanSettings {
        double_feed: false,
        ..SETTINGS
    };
    scan(&mut s, settings).1.unwrap();
    assert_eq!(s.warnings().len(), 1);
}

#[test]
fn waits_for_an_image_that_is_not_there_yet() {
    let mut state = with(&[(10, 10)]);
    state.faults = vec![(0x28, 2, NOT_YET), (0x28, 0, NOT_YET), (0xf1, 1, NOT_YET)];
    let (_, mut s) = open(state);
    let (pages, end) = scan(&mut s, SETTINGS);
    end.unwrap();
    assert_eq!(pages.len(), 2);
}

#[test]
fn a_change_reported_first_is_no_error() {
    let mut state = with(&[(10, 10)]);
    state.faults = vec![(0xc2, 0, ATTENTION), (0x31, 0, ATTENTION)];
    let (_, mut s) = open(state);
    let (pages, end) = scan(&mut s, SETTINGS);
    end.unwrap();
    assert_eq!(pages.len(), 2);
}

#[test]
fn lost_image_data_is_an_error_and_never_a_shorter_page() {
    let mut state = with(&[(10, 10)]);
    state.loses = 90;
    let (_, mut s) = open(state);
    let (pages, end) = scan(&mut s, SETTINGS);
    assert!(matches!(end, Err(Error::Protocol(_))) && pages.is_empty());
}

#[test]
fn after_a_timeout_nothing_more_is_sent() {
    let mut state = with(&[(10, 10)]);
    state.silent = Some(0x31);
    let (fake, mut s) = open(state);
    let (_, end) = scan(&mut s, SETTINGS);
    assert!(matches!(end, Err(Error::Timeout(_))));
    let sent = fake.0.borrow().log.len();
    assert!(scan(&mut s, SETTINGS).1.is_err());
    assert_eq!(fake.0.borrow().log.len(), sent);
}

#[test]
fn stopping_keeps_the_sheets_that_are_done() {
    let (fake, mut s) = open(with(&[(10, 10), (10, 10), (10, 10)]));
    let stop = AtomicBool::new(false);
    let mut pages = 0;
    let end = s.scan_each(SETTINGS, &stop, |_| {
        pages += 1;
        stop.store(true, Ordering::SeqCst);
    });
    assert_eq!((end.unwrap(), pages), (End::Cancelled, 2));
    assert_eq!(fake.0.borrow().log.last(), Some(&0xf1));
}

#[test]
fn a_resolution_the_scanner_does_not_have() {
    let (fake, mut s) = open(with(&[(10, 10)]));
    let settings = ScanSettings {
        dpi: 1200,
        ..SETTINGS
    };
    assert!(matches!(scan(&mut s, settings).1, Err(Error::Rejected(_))));
    assert!(fake.0.borrow().log.is_empty());
}

#[test]
fn the_udev_rule_names_every_model() {
    let rules = include_str!("../../../packaging/linux/70-lectoscan-usb.rules");
    for m in lectoscan_proto::classic::USB_MODELS {
        for (vendor, product) in m.ids {
            let line = rules
                .lines()
                .find(|l| l.contains(&format!("\"{vendor:04x}\"")))
                .unwrap();
            assert!(line.contains(&format!("{product:04x}")), "{}", m.name);
        }
    }
}
