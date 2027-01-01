//! A simulated scanner behind [`Pipe`], for tests. It keeps to the order of the transfers
//! strictly: anything out of turn is a timeout, as on a real one.

use std::collections::VecDeque;
use std::io;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use lectoscan_net::{Error, Stop};
use lectoscan_proto::classic::{ColorOrder, usb_model};

use crate::UsbScanner;
use crate::wire::Pipe;

/// Key, ASC and ASCQ of an error.
pub type Sense = (u8, u8, u8);
const EMPTY: Sense = (3, 0x80, 0x03);

/// Lines of the front and the back of a sheet.
pub type Sheet = (usize, usize);

/// What the scanner has and does.
#[derive(Default)]
pub struct State {
    /// Sheets in the feeder.
    pub sheets: VecDeque<Sheet>,
    /// Fills short reads up to the length asked for.
    pub fills: bool,
    /// Reports the end of the paper with the first side that is read to its end.
    pub ends_early: bool,
    /// Answers to give instead of doing a command: opcode, how many times to pass, sense.
    pub faults: Vec<(u8, usize, Sense)>,
    /// Behind Windows' scanner driver on USB 2: more is asked for than is meant, in steps of 1024,
    /// and only a packet that is not full (512) ends a read. What comes next is in it too.
    pub driver: bool,
    /// How often that happened.
    pub glued: usize,
    /// A refused read has no data part at all.
    pub bare_refusals: bool,
    /// Loses this many bytes of the first image read.
    pub loses: usize,
    /// Answers this opcode once with a status that is none.
    pub garbles: Option<u8>,
    /// Never answers this opcode.
    pub silent: Option<u8>,
    /// A sheet is stuck: it never gets to the next part of its image.
    pub stuck: bool,
    /// The person stops the scan after this many image reads.
    pub stops: Option<(usize, Stop)>,
    /// The longest anything was waited for.
    pub longest: Duration,
    /// Pulled out: every transfer fails.
    pub gone: bool,
    /// The user ID on its profiles; empty: it has no profiles.
    pub user_id: String,
    /// The ID of the profile chosen on its panel.
    pub chosen: String,
    /// Who signed in, and what the panel's mode was last set to.
    pub signed_in: Option<String>,
    pub panel_mode: Option<u8>,
    /// Answers a program before did not read.
    pub unread: VecDeque<Vec<u8>>,
    /// It sleeps.
    pub asleep: bool,
    /// It was told to count sheets from 0 again.
    pub counts_from_zero: bool,
    /// The Scan button is held.
    pub button: bool,
    /// The Scan button is held, as an S1500 says it.
    pub held: bool,
    /// The only order of colours it takes, any if `None`.
    pub order: Option<ColorOrder>,
    /// Byte 16 of the hardware status: not 0 while its Wi-Fi is on.
    pub wifi: u8,

    /// Opcodes seen, READ of an image as 0x28 and of its size as 0x80.
    pub log: Vec<u8>,
    /// Parameters of the last MODE SELECT for double feeds.
    pub double_feed: Option<u8>,
    /// Parameters of the last SET WINDOW.
    pub windows: Vec<u8>,
    /// Where it is in a scan.
    pub inner: Inner,
}

/// Where the scanner is in a scan; its own business.
#[derive(Default)]
pub struct Inner {
    panel_step: u8,
    panel_block: Vec<u8>,
    panel_document: Vec<u8>,
    panel_answer: Option<Vec<u8>>,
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

thread_local! {
    /// Every scanner in this thread behaves as with [`State::driver`].
    pub static BEHIND_DRIVER: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The scanner; clones are the same one, so a test can look at it and change it while it is open.
#[derive(Clone, Default)]
pub struct Fake(Arc<Mutex<State>>);

impl Fake {
    /// A scanner in this state.
    pub fn new(state: State) -> Fake {
        Fake(Arc::new(Mutex::new(state)))
    }

    /// Its state.
    pub fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Connects to it as an iX1600.
    pub fn connect(&self) -> Result<UsbScanner, Error> {
        let model = usb_model(0x04c5, 0x1632).expect("a known model");
        UsbScanner::with_pipe(Box::new(self.clone()), model)
    }
}

fn sense(s: Sense) -> [u8; 18] {
    let mut b = [0u8; 18];
    (b[0], b[2], b[7], b[12], b[13]) = (0xf0, s.0, 10, s.1, s.2);
    b
}

impl State {
    fn answer(&mut self, data: Option<Vec<u8>>, status: u8) {
        self.inner.replies.extend(data);
        let mut s = vec![0u8; 13];
        (s[0], s[9]) = (0x53, status);
        self.inner.replies.push_back(s);
    }

    fn refuse(&mut self, s: Sense, reads: bool) {
        self.inner.sense = sense(s);
        // a read still has its data part
        self.answer((reads && !self.bare_refusals).then(Vec::new), 2);
    }

    fn run(&mut self, out: &[u8]) {
        let c = std::mem::take(&mut self.inner.command);
        let op = c[0];
        let size = op == 0x28 && c[2] == 0x80;
        let reads = matches!(op, 0x12 | 0x1c | 0xc2 | 0x28);
        if op != 0x03 {
            self.log.push(if size { 0x80 } else { op });
        }
        if self.silent == Some(op) {
            return;
        }
        if self.garbles == Some(op) {
            self.garbles = None;
            return self.inner.replies.extend([Vec::new(), vec![0x55; 13]]);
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
                let s = self.inner.sense;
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
                let mut d = vec![0u8; 32];
                d[3] = if self.sheets.is_empty() { 0x80 } else { 0 };
                (d[4], d[16]) = (
                    u8::from(self.button) | u8::from(self.held) << 5 | u8::from(self.asleep) << 7,
                    self.wifi,
                );
                // set for no reason, as on an iX1600
                d[14] = 0x20;
                d.truncate(c[8].into());
                self.answer(Some(d), 0);
            }
            0x15 => {
                if out[4] == 0x38 {
                    self.double_feed = Some(out[6]);
                }
                self.counts_from_zero |= out[4] == 0x2f && out[6] == 1;
                if out[4] == 0x2c {
                    self.panel_mode = Some(out[6]);
                }
                self.answer(None, 0);
            }
            0x24 if self.order.is_some_and(|o| out[0x32..0x34] != o.code()) => {
                self.refuse((5, 0x26, 0), false);
            }
            0x24 => {
                self.windows = out.to_vec();
                let dpi = usize::from(u16::from_be_bytes([out[10], out[11]]));
                let units = u32::from_be_bytes([out[22], out[23], out[24], out[25]]) as usize;
                self.inner.width = units * dpi / 1200;
                self.answer(None, 0);
            }
            0x1d if out.starts_with(b"SETUP PROF INFO ") => self.panel(&out[16..]),
            0x1c => {
                let asked = usize::from(u16::from_be_bytes([c[3], c[4]]));
                let d = self.inner.panel_answer.take().expect("nothing to read");
                assert_eq!(d.len(), asked, "answer read with another length");
                self.answer(Some(d), 0);
            }
            0x31 if c[1] == 2 => self.answer(None, 0),
            0x31 => match self.sheets.pop_front() {
                None => self.refuse(EMPTY, false),
                Some((front, back)) => {
                    self.inner.taken = [0, 0];
                    self.inner.image = [self.draw(front, 0), self.draw(back, 1)];
                    self.answer(None, 0);
                }
            },
            0x1b => {
                self.inner.sides = out.len();
                self.answer(None, 0);
            }
            0x28 if size => {
                let mut d = vec![0u8; 32];
                d[..4].copy_from_slice(&(self.inner.width as u32).to_be_bytes());
                // the window's length: it does not know the paper's yet
                d[4..8].copy_from_slice(&(self.window_lines() as u32).to_be_bytes());
                self.answer(Some(d), 0);
            }
            0x28 if self.stuck => self.refuse((3, 0x80, 0x13), true),
            0x28 => {
                if let Some((left, stop)) = &mut self.stops {
                    *left = left.saturating_sub(1);
                    if *left == 0 {
                        stop.ask();
                    }
                }
                self.read_image(&c);
            }
            _ => self.answer(None, 0),
        }
    }

    /// One step of an exchange with the touch panel.
    fn panel(&mut self, p: &[u8]) {
        assert!(self.inner.panel_answer.is_none(), "answer not read");
        assert_eq!(p[0], self.inner.panel_step, "step out of turn");
        let count = u32::from_be_bytes(p[8..12].try_into().unwrap()) as usize;
        let mut ack = vec![0u8; 8];
        let mut next = p[0] + 1;
        match p[0] {
            0 => self.inner.panel_block = vec![0; count],
            1 => {
                assert_eq!(p.len() - 16, self.inner.panel_block.len());
                self.inner.panel_block = p[16..].to_vec();
            }
            2 => {
                let d = self.panel_document();
                ack[4..].copy_from_slice(&(d.len() as u32).to_be_bytes());
                next = if d.is_empty() { 4 } else { 3 };
                self.inner.panel_document = d;
            }
            3 => {
                ack = vec![0; 8];
                ack.append(&mut self.inner.panel_document);
                assert_eq!(ack.len(), count);
                ack.resize(count + 8, 0);
            }
            _ => next = 0,
        }
        self.inner.panel_step = next;
        self.inner.panel_answer = Some(ack);
        self.answer(None, 0);
    }

    /// What it answers to the block of an exchange.
    fn panel_document(&mut self) -> Vec<u8> {
        let b = &self.inner.panel_block;
        let doc = match (b[0], b[1]) {
            (1, 0) if self.user_id.is_empty() => serde_json::json!({"profiles": []}),
            (1, 0) => serde_json::json!({"profiles": [{"user_id": self.user_id}]}),
            (2, 0) => serde_json::json!({"profiles": [{"prof_id": self.chosen}]}),
            (2, 0x10) => {
                let v: serde_json::Value = serde_json::from_slice(&b[16..]).unwrap();
                self.signed_in = v["current_user_id"].as_str().map(str::to_owned);
                return Vec::new();
            }
            other => panic!("nothing Lectoscan may ask for: {other:?}"),
        };
        let text = doc.to_string();
        let mut d = vec![0u8; 12];
        d.extend((text.len() as u32).to_le_bytes());
        d.extend(text.bytes());
        d
    }

    fn window_lines(&self) -> usize {
        let dpi = u32::from(u16::from_be_bytes([self.windows[10], self.windows[11]]));
        let units = u32::from_be_bytes(self.windows[26..30].try_into().unwrap());
        (units * dpi / 1200) as usize
    }

    /// Inverted: the front red with a black last line, the back blue.
    fn draw(&self, lines: usize, side: usize) -> Vec<u8> {
        let color: [u8; 3] = [[0x20, 0xe0, 0xe0], [0xe0, 0xe0, 0x20]][side];
        let mut b = match self.order {
            Some(ColorOrder::Bgr) => {
                let [r, g, b] = color;
                [b, g, r].repeat(self.inner.width * lines)
            }
            Some(ColorOrder::Lines) => {
                let line: Vec<u8> = color
                    .iter()
                    .flat_map(|&c| vec![c; self.inner.width])
                    .collect();
                line.repeat(lines)
            }
            _ => color.repeat(self.inner.width * lines),
        };
        if side == 0 {
            let from = b.len().saturating_sub(self.inner.width * 3 * 16);
            b[from..].fill(0xff);
        }
        b
    }

    fn read_image(&mut self, c: &[u8]) {
        let asked = u32::from_be_bytes([0, c[6], c[7], c[8]]) as usize;
        let side = usize::from(c[5] == 0x80);
        assert!(side < self.inner.sides, "side not scanned");
        self.inner.taken[side] += asked;
        let room = self.inner.width * 3 * self.window_lines();
        assert!(
            self.inner.taken[side] <= room,
            "asked for more than the image"
        );
        let rest = &mut self.inner.image[side];
        let n = asked.min(rest.len());
        let mut data: Vec<u8> = rest.drain(..n).collect();
        data.truncate(n - self.loses.min(n));
        self.loses = 0;
        if n == asked {
            return self.answer(Some(data), 0);
        }
        self.inner.sense = sense((0, 0, 0));
        self.inner.sense[2] |= 0x20;
        self.inner.sense[3..7].copy_from_slice(&((asked - n) as u32).to_be_bytes());
        if self.ends_early
            || self.inner.image[..self.inner.sides]
                .iter()
                .all(Vec::is_empty)
        {
            self.inner.sense[2] |= 0x40;
        }
        if self.fills {
            data.resize(asked, 0x55);
        }
        self.answer(Some(data), 2);
    }
}

impl Pipe for Fake {
    fn write(&mut self, data: &[u8], limit: Duration) -> io::Result<()> {
        let mut s = self.state();
        s.longest = s.longest.max(limit);
        if s.gone {
            return Err(io::ErrorKind::NotConnected.into());
        }
        assert!(
            s.inner.replies.is_empty() || !s.unread.is_empty(),
            "command before the last answer was read"
        );
        if s.inner.expects > 0 {
            assert_eq!(data.len(), s.inner.expects, "parameters of another length");
            s.inner.expects = 0;
            s.run(data);
            return Ok(());
        }
        assert_eq!((data.len(), data[0]), (31, 0x43), "no command envelope");
        let c = data[19..].to_vec();
        s.inner.expects = match c[0] {
            0x15 | 0x1b => c[4].into(),
            0x1d => u16::from_be_bytes([c[3], c[4]]).into(),
            0x24 | 0x2a => u32::from_be_bytes([0, c[6], c[7], c[8]]) as usize,
            _ => 0,
        };
        s.inner.command = c;
        if s.inner.expects == 0 {
            s.run(&[]);
        }
        Ok(())
    }

    fn read(&mut self, len: usize, limit: Duration) -> io::Result<Vec<u8>> {
        let mut s = self.state();
        s.longest = s.longest.max(limit);
        if s.gone {
            return Err(io::ErrorKind::NotConnected.into());
        }
        if let Some(d) = s.unread.pop_front() {
            return Ok(d);
        }
        let mut d = s.inner.replies.pop_front().ok_or(io::ErrorKind::TimedOut)?;
        assert!(d.len() <= len);
        if s.driver || BEHIND_DRIVER.get() {
            let room = len.next_multiple_of(1024);
            // an empty transfer is a packet that is not full
            while !d.is_empty() && d.len().is_multiple_of(512) && d.len() < room {
                let Some(next) = s.inner.replies.pop_front() else {
                    // nothing ends the read
                    return Err(io::ErrorKind::TimedOut.into());
                };
                d.extend(next);
                s.glued += 1;
            }
        }
        Ok(d)
    }
}
