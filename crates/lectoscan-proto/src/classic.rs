//! The classic SCSI-like command set of the Fujitsu, PFU and Ricoh scanners, as spoken over USB.
//!
//! Facts about it (opcodes, offsets, order) are collected with their sources in
//! `docs/scanners-usb.md`; the byte layouts match the USB captures in the Apache-2.0 iX500 driver
//! of stapelberg/scan2drive. Tried on an iX1600.

use crate::scsi::Side;

/// Length of a command envelope.
pub const COMMAND_LEN: usize = 31;
/// Length of a status envelope.
pub const STATUS_LEN: usize = 13;
const CDB_AT: usize = 19;

/// Packs a command block (at most 12 bytes) into the 31-byte envelope; `None` if it is longer.
pub fn command_envelope(cdb: &[u8]) -> Option<[u8; COMMAND_LEN]> {
    let mut b = [0u8; COMMAND_LEN];
    b[0] = 0x43;
    b.get_mut(CDB_AT..CDB_AT + cdb.len())?.copy_from_slice(cdb);
    Some(b)
}

/// The SCSI status byte of a 13-byte status envelope; `None` if it is not one.
pub fn status_byte(envelope: &[u8]) -> Option<u8> {
    (envelope.len() == STATUS_LEN && envelope[0] == 0x53).then(|| envelope[9])
}

/// The "incorrect length" bit of sense data: the read brought fewer bytes than asked, the
/// information field says how many fewer.
pub fn incorrect_length(sense: &[u8]) -> bool {
    sense.get(2).is_some_and(|b| b & 0x20 != 0)
}

/// The window number of a side.
pub fn window_id(side: Side) -> u8 {
    match side {
        Side::Front => 0x00,
        Side::Back => 0x80,
    }
}

/// A USB scanner Lectoscan knows by its IDs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UsbModel {
    /// Model name.
    pub name: &'static str,
    /// Vendor and product IDs (Fujitsu/PFU `04c5`, Ricoh `05ca`).
    pub ids: &'static [(u16, u16)],
    /// Needs the resolution announced before the scan and a JPEG quantisation table, takes a
    /// gamma table of 256 entries whatever it says, and must not be asked whether it is ready
    /// after a feed (iX500, iX100).
    pub early: bool,
    /// Has a touch panel whose Scan button works once a computer has signed in (see
    /// [`crate::usb_panel`]).
    pub panel: bool,
    /// From before the iX500: asked for the short hardware status only, and its Scan button also
    /// shows in bit 5 of byte 4 while it is held.
    pub old: bool,
    /// Notices double feeds by ultrasound.
    pub ultrasound: bool,
}

/// How the colours of an image follow each other. Which one a scanner takes shows only when the
/// window is set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorOrder {
    /// Red, green, blue for each pixel.
    Rgb,
    /// Blue, green, red for each pixel.
    Bgr,
    /// A line of red, one of green, one of blue.
    Lines,
}

impl ColorOrder {
    /// All of them, the usual one first.
    pub const ALL: [ColorOrder; 3] = [ColorOrder::Rgb, ColorOrder::Bgr, ColorOrder::Lines];

    /// Bytes `2A` and `2B` of a window.
    pub fn code(self) -> [u8; 2] {
        match self {
            ColorOrder::Rgb => [1, 0],
            ColorOrder::Bgr => [1, 5],
            ColorOrder::Lines => [0, 0],
        }
    }

    /// Puts whole lines of `width` pixels into the order red, green, blue.
    pub fn sort(self, data: &mut [u8], width: usize) {
        match self {
            ColorOrder::Rgb => {}
            ColorOrder::Bgr => data
                .as_chunks_mut::<3>()
                .0
                .iter_mut()
                .for_each(|p| p.swap(0, 2)),
            ColorOrder::Lines => {
                for line in data.chunks_exact_mut((width * 3).max(1)) {
                    let planes = line.to_vec();
                    for (x, p) in line.as_chunks_mut::<3>().0.iter_mut().enumerate() {
                        for (c, v) in p.iter_mut().enumerate() {
                            *v = planes[c * width + x];
                        }
                    }
                }
            }
        }
    }
}

/// ScanSnaps that speak the classic command set (`docs/scanners-usb.md`, section 2).
pub const USB_MODELS: &[UsbModel] = &[
    UsbModel {
        name: "ScanSnap iX1600",
        ids: &[(0x04c5, 0x1632), (0x05ca, 0x03cb)],
        early: false,
        panel: true,
        old: false,
        ultrasound: true,
    },
    UsbModel {
        name: "ScanSnap iX1500",
        ids: &[(0x04c5, 0x159f)],
        early: false,
        panel: true,
        old: false,
        ultrasound: true,
    },
    UsbModel {
        name: "ScanSnap iX1400",
        ids: &[(0x04c5, 0x1630), (0x05ca, 0x03ca)],
        early: false,
        panel: false,
        old: false,
        ultrasound: true,
    },
    UsbModel {
        name: "ScanSnap iX1300",
        ids: &[(0x04c5, 0x162c), (0x05ca, 0x03c9)],
        early: false,
        panel: false,
        old: false,
        ultrasound: true,
    },
    UsbModel {
        name: "ScanSnap iX500",
        // the second one: iX500EE
        ids: &[(0x04c5, 0x132b), (0x04c5, 0x13f3)],
        early: true,
        panel: false,
        old: false,
        ultrasound: true,
    },
    UsbModel {
        name: "ScanSnap iX100",
        ids: &[(0x04c5, 0x13f4), (0x05ca, 0x03c8)],
        early: true,
        panel: false,
        old: false,
        ultrasound: true,
    },
    UsbModel {
        name: "ScanSnap S1500",
        ids: &[(0x04c5, 0x11a2)],
        early: false,
        panel: false,
        old: true,
        ultrasound: true,
    },
    UsbModel {
        name: "ScanSnap S510",
        ids: &[(0x04c5, 0x1155), (0x04c5, 0x116f)],
        early: false,
        panel: false,
        old: true,
        ultrasound: false,
    },
    UsbModel {
        name: "ScanSnap S500",
        ids: &[(0x04c5, 0x10fe), (0x04c5, 0x1135)],
        early: false,
        panel: false,
        old: true,
        ultrasound: false,
    },
];

/// The known scanner with these USB IDs.
pub fn usb_model(vendor: u16, product: u16) -> Option<&'static UsbModel> {
    USB_MODELS
        .iter()
        .find(|m| m.ids.contains(&(vendor, product)))
}

/// What a scanner says it can do (INQUIRY page `F0`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Capabilities {
    /// Widest scan in 1/1200 inch.
    pub max_width: u32,
    /// Longest scan in 1/1200 inch.
    pub max_length: u32,
    /// Highest resolution in dpi.
    pub max_dpi: u16,
    /// Reads both sides.
    pub duplex: bool,
    /// Scans in colour.
    pub color: bool,
    /// Takes SCANNER CONTROL (`F1`).
    pub control: bool,
    /// Can deliver baseline JPEG itself.
    pub jpeg: bool,
    /// Bits of its analogue-digital converter: the size of a gamma table.
    pub depth: u8,
    /// Has no gamma table of its own and needs one sent.
    pub needs_gamma: bool,
}

/// Allocation length of the capability page.
pub const CAPABILITIES_LEN: u8 = 0xCC;

/// Reads the capability page; `None` if it is too short or makes no sense.
pub fn parse_capabilities(d: &[u8]) -> Option<Capabilities> {
    if d.len() < 0x32 {
        return None;
    }
    // an old scanner may say less; what is missing it cannot do
    let mut all = d.to_vec();
    all.resize(all.len().max(0x5b), 0);
    let d = &all[..];
    let u16_at = |o: usize| u32::from(u16::from_be_bytes([d[o], d[o + 1]]));
    let u32_at = |o: usize| u32::from_be_bytes([d[o], d[o + 1], d[o + 2], d[o + 3]]);
    // sizes are in pixels at the basic resolution
    let units = |pixels: u32, dpi: u32| -> Option<u32> {
        let v = u64::from(pixels) * 1200 / u64::from((dpi > 0).then_some(dpi)?);
        u32::try_from(v).ok().filter(|&v| v > 0)
    };
    Some(Capabilities {
        max_width: units(u32_at(0x14), u16_at(0x05))?,
        max_length: units(u32_at(0x18), u16_at(0x07))?,
        max_dpi: u16_at(0x0a).min(u16_at(0x0c)) as u16,
        duplex: d[0x20] & 0x10 != 0,
        color: d[0x1c] & 0x80 != 0,
        control: d[0x31] & 0x02 != 0,
        jpeg: d[0x5a] & 0x08 != 0,
        depth: d[0x21] & 0x0f,
        needs_gamma: d[0x57] >> 4 == 0 && d[0x57] & 0x0f != 0,
    })
}

/// The scanned area for one resolution.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Area {
    /// Resolution in dpi.
    pub dpi: u16,
    /// Width in pixels, a multiple of 8.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
}

/// Longest scan asked for, in 1/1200 inch: the height ScanSnap Home sets on the iX1600.
const LENGTH: u32 = 0x45a4;

impl Area {
    /// The whole width the scanner has, and a length for A4 and Legal paper.
    pub fn new(caps: &Capabilities, dpi: u16) -> Area {
        let px = |units: u32| (u64::from(units) * u64::from(dpi) / 1200) as u32;
        Area {
            dpi,
            width: px(caps.max_width) / 8 * 8,
            height: px(caps.max_length.min(LENGTH)),
        }
    }

    fn units(&self, pixels: u32) -> u32 {
        (u64::from(pixels) * 1200 / u64::from(self.dpi.max(1))) as u32
    }
}

/// The parameters of SET WINDOW: a header of 8 bytes and 64 bytes per side. Colour, 8 bits, not
/// compressed.
pub fn windows(area: &Area, sides: &[Side], own_gamma: bool, order: ColorOrder) -> Vec<u8> {
    let mut out = vec![0, 0, 0, 0, 0, 0, 0, 64];
    for (i, &side) in sides.iter().enumerate() {
        let mut w = [0u8; 64];
        let (width, height) = (area.units(area.width), area.units(area.height));
        w[0x00] = window_id(side);
        w[0x02..0x04].copy_from_slice(&area.dpi.to_be_bytes());
        w[0x04..0x06].copy_from_slice(&area.dpi.to_be_bytes());
        w[0x0e..0x12].copy_from_slice(&width.to_be_bytes());
        w[0x12..0x16].copy_from_slice(&height.to_be_bytes());
        w[0x19] = 5; // colour
        w[0x1a] = 8; // bits per colour
        w[0x28] = 0xc1; // colour parameters follow
        w[0x29] = if own_gamma { 0x80 } else { 0 };
        w[0x2a..0x2c].copy_from_slice(&order.code());
        if i == 0 {
            // the paper: only in the first window
            w[0x35] = 0xc0;
            w[0x36..0x3a].copy_from_slice(&width.to_be_bytes());
            w[0x3a..0x3e].copy_from_slice(&height.to_be_bytes());
        }
        out.extend_from_slice(&w);
    }
    out
}

/// A MODE SELECT parameter list of one 8-byte page.
fn mode_page(page: u8, b2: u8, b3: u8) -> [u8; 12] {
    [0, 0, 0, 0, page, 6, b2, b3, 0, 0, 0, 0]
}

/// The scan ends where the paper ends, with a margin before and after it. Without the margin an
/// iX1600 cut 1 to 3 mm off a sheet that went in slightly askew.
pub fn page_length_mode() -> [u8; 12] {
    let mut m = mode_page(0x3c, 0, 0x80);
    m[9] = 0xc0;
    m
}

/// Double feed detection by ultrasound: the scanner stops with sense 3/80/07. Off: never.
pub fn double_feed_mode(on: bool) -> [u8; 12] {
    mode_page(0x38, if on { 0x90 } else { 0 }, 0)
}

/// No scanning ahead, and images left over in the scanner are thrown away.
pub fn buffer_mode() -> [u8; 12] {
    mode_page(0x3a, 0x80, 0xc0)
}

/// Announces the resolution (iX500, iX100: needed above 300 dpi).
pub fn preread(area: &Area) -> [u8; 32] {
    let mut b = [0u8; 32];
    b[..16].copy_from_slice(b"SET PRE READMODE");
    b[16..18].copy_from_slice(&area.dpi.to_be_bytes());
    b[18..20].copy_from_slice(&area.dpi.to_be_bytes());
    b[20..24].copy_from_slice(&area.units(area.width).to_be_bytes());
    b[24..28].copy_from_slice(&area.units(area.height).to_be_bytes());
    b[28] = 5; // colour
    b
}

/// A gamma table that changes nothing: `depth` bits in (8 to 10), 8 bits out.
pub fn plain_gamma(depth: u8) -> Vec<u8> {
    let depth = depth.clamp(8, 10);
    let entries = 1u16 << depth;
    let mut b = vec![0, 0, 0x10, 0];
    b.extend_from_slice(&entries.to_be_bytes());
    b.extend_from_slice(&256u16.to_be_bytes());
    b.extend_from_slice(&[0, 0]);
    b.extend((0..entries).map(|i| (i >> (depth - 8)) as u8));
    b
}

/// The example tables of the JPEG standard (ITU T.81, annex K.1), row by row.
const LUMA: [u8; 64] = [
    16, 11, 10, 16, 24, 40, 51, 61, 12, 12, 14, 19, 26, 58, 60, 55, 14, 13, 16, 24, 40, 57, 69, 56,
    14, 17, 22, 29, 51, 87, 80, 62, 18, 22, 37, 56, 68, 109, 103, 77, 24, 35, 55, 64, 81, 104, 113,
    92, 49, 64, 78, 87, 103, 121, 120, 101, 72, 92, 95, 98, 112, 100, 103, 99,
];
const CHROMA: [u8; 64] = [
    17, 18, 24, 47, 99, 99, 99, 99, 18, 21, 26, 66, 99, 99, 99, 99, 24, 26, 56, 99, 99, 99, 99, 99,
    47, 66, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99,
    99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99,
];

/// The JPEG quantisation tables, a fifth of the standard's example values (quality 90) in zigzag
/// order. The iX500 and iX100 want them even for scans that are not compressed.
pub fn quantisation() -> Vec<u8> {
    let mut order: Vec<usize> = (0..64).collect();
    // along the diagonals, every other one upwards
    order.sort_by_key(|&i| {
        let (row, col) = (i / 8, i % 8);
        let d = row + col;
        (d, if d % 2 == 0 { col } else { row })
    });
    let mut b = vec![0, 0, 0, 0, 0, 64, 0, 64, 0, 0];
    for table in [LUMA, CHROMA] {
        b.extend(
            order
                .iter()
                .map(|&i| ((table[i] as u16 * 20 + 50) / 100) as u8),
        );
    }
    b
}

/// The size of the image being scanned (READ of type `80`): width and height in pixels.
pub fn parse_pixel_size(d: &[u8]) -> Option<(u32, u32)> {
    let at = |o: usize| Some(u32::from_be_bytes(d.get(o..o + 4)?.try_into().ok()?));
    let (w, h) = (at(0)?, at(4)?);
    (w > 0 && h > 0).then_some((w, h))
}

/// Whether the hardware status (`C2`) says there is paper in the feeder; `None` if it is too short.
pub fn paper_loaded(status: &[u8]) -> Option<bool> {
    status.get(3).map(|b| b & 0x80 == 0)
}

/// Command blocks.
pub mod cdb {
    use super::window_id;
    use crate::scsi::Side;

    fn len3(n: u32) -> [u8; 3] {
        let b = n.to_be_bytes();
        [b[1], b[2], b[3]]
    }

    /// TEST UNIT READY.
    pub fn ready() -> [u8; 6] {
        [0; 6]
    }

    /// REQUEST SENSE, 18 bytes.
    pub fn request_sense() -> [u8; 6] {
        [0x03, 0, 0, 0, 0x12, 0]
    }

    /// INQUIRY, 96 bytes.
    pub fn inquiry() -> [u8; 6] {
        [0x12, 0, 0, 0, 0x60, 0]
    }

    /// INQUIRY of the capability page.
    pub fn capabilities() -> [u8; 6] {
        [0x12, 1, 0xf0, 0, super::CAPABILITIES_LEN, 0]
    }

    /// MODE SELECT with `len` bytes.
    pub fn mode_select(len: u8) -> [u8; 6] {
        [0x15, 0x10, 0, 0, len, 0]
    }

    /// SCAN for `sides` windows.
    pub fn scan(sides: u8) -> [u8; 6] {
        [0x1b, 0, 0, 0, sides, 0]
    }

    /// SEND DIAGNOSTIC with `len` bytes.
    pub fn send_diagnostic(len: u8) -> [u8; 6] {
        [0x1d, 0, 0, 0, len, 0]
    }

    /// SET WINDOW with `len` bytes.
    pub fn set_window(len: u32) -> [u8; 10] {
        let l = len3(len);
        [0x24, 0, 0, 0, 0, 0, l[0], l[1], l[2], 0]
    }

    /// READ of `len` image bytes of one side.
    pub fn read_image(side: Side, len: u32) -> [u8; 10] {
        let l = len3(len);
        [0x28, 0, 0, 0, 0, window_id(side), l[0], l[1], l[2], 0]
    }

    /// READ of the image size, 32 bytes.
    pub fn read_size(side: Side) -> [u8; 10] {
        [0x28, 0, 0x80, 0, 0, window_id(side), 0, 0, 0x20, 0]
    }

    /// SEND of a gamma table.
    pub fn send_gamma(len: u32) -> [u8; 10] {
        let l = len3(len);
        [0x2a, 0, 0x83, 0, 0, 0, l[0], l[1], l[2], 0]
    }

    /// SEND of the quantisation tables.
    pub fn send_quantisation(len: u32) -> [u8; 10] {
        let l = len3(len);
        [0x2a, 0, 0x88, 0, 0, 0, l[0], l[1], l[2], 0]
    }

    /// OBJECT POSITION: pull in the next sheet.
    pub fn feed() -> [u8; 10] {
        [0x31, 1, 0, 0, 0, 0, 0, 0, 0, 0]
    }

    /// GET HARDWARE STATUS, 12 bytes.
    pub fn status() -> [u8; 10] {
        [0xc2, 0, 0, 0, 0, 0, 0, 0, 12, 0]
    }

    /// The same, 32 bytes: with the Wi-Fi bits in byte 16.
    pub fn long_status() -> [u8; 10] {
        [0xc2, 0, 0, 0, 0, 0, 0, 0, 32, 0]
    }

    /// SEND DIAGNOSTIC with `len` bytes of parameters, also more than 255.
    pub fn send_long_diagnostic(len: u16) -> [u8; 6] {
        let l = len.to_be_bytes();
        [0x1d, 0, 0, l[0], l[1], 0]
    }

    /// RECEIVE DIAGNOSTIC RESULTS.
    pub fn read_diagnostic(len: u16) -> [u8; 6] {
        let l = len.to_be_bytes();
        [0x1c, 0, 0, l[0], l[1], 0]
    }

    /// OBJECT POSITION: no more sheets are wanted (ends "Scanning" on a touch panel).
    pub fn end_feed() -> [u8; 10] {
        [0x31, 0x02, 0, 0, 0, 0, 0, 0, 0, 0]
    }

    /// SCANNER CONTROL: lamp on.
    pub fn lamp_on() -> [u8; 10] {
        [0xf1, 0x05, 0, 0, 0, 0, 0, 0, 0, 0]
    }

    /// SCANNER CONTROL: ends the scan job, also one that still runs.
    pub fn end_job() -> [u8; 10] {
        [0xf1, 0x04, 0, 0, 0, 0, 0, 0, 0, 0]
    }

    /// SCANNER CONTROL: are `len` image bytes of this side ready?
    pub fn image_ready(side: Side, len: u32) -> [u8; 10] {
        let l = len3(len);
        [0xf1, 0x10, window_id(side), 0, 0, 0, l[0], l[1], l[2], 0]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page() -> Vec<u8> {
        let mut d = vec![0u8; 0x80];
        d[0x05..0x09].copy_from_slice(&[0x02, 0x58, 0x02, 0x58]); // basic 600 dpi
        d[0x0a..0x0e].copy_from_slice(&[0x02, 0x58, 0x02, 0x58]);
        d[0x14..0x18].copy_from_slice(&5200u32.to_be_bytes());
        d[0x18..0x1c].copy_from_slice(&20000u32.to_be_bytes());
        d[0x1c] = 0x80;
        d[0x20] = 0x90;
        d[0x21] = 0x08;
        d[0x31] = 0x02;
        d[0x57] = 0x01;
        d
    }

    #[test]
    fn the_envelope_carries_the_command_at_offset_19() {
        // INQUIRY as captured from an iX500 (scan2drive)
        let e = command_envelope(&cdb::inquiry()).unwrap();
        assert_eq!(e.len(), 31);
        assert_eq!((e[0], &e[19..25]), (0x43, &[0x12, 0, 0, 0, 0x60, 0][..]));
        assert!(e[1..19].iter().chain(&e[25..]).all(|&b| b == 0));
        assert!(command_envelope(&[0; 12]).is_some());
        assert_eq!(command_envelope(&[0; 13]), None);
    }

    #[test]
    fn only_a_whole_status_envelope_counts() {
        let mut s = [0u8; 13];
        s[0] = 0x53;
        s[9] = 2;
        assert_eq!(status_byte(&s), Some(2));
        assert_eq!(status_byte(&s[..12]), None);
        s[0] = 0;
        assert_eq!(status_byte(&s), None);
    }

    #[test]
    fn capabilities_are_in_twelve_hundredths_of_an_inch() {
        let c = parse_capabilities(&page()).unwrap();
        assert_eq!((c.max_width, c.max_length, c.max_dpi), (10400, 40000, 600));
        assert!(c.duplex && c.color && c.control && c.needs_gamma && !c.jpeg);
        assert_eq!(c.depth, 8);
        assert_eq!(parse_capabilities(&page()[..0x31]), None);
        // an old scanner that says less
        let short = parse_capabilities(&page()[..0x40]).unwrap();
        assert_eq!((short.max_width, short.needs_gamma), (c.max_width, false));
        let mut broken = page();
        broken[0x05..0x07].fill(0);
        assert_eq!(parse_capabilities(&broken), None);
    }

    #[test]
    fn a_scanner_with_its_own_gamma_needs_none() {
        let mut d = page();
        d[0x57] = 0x41;
        assert!(!parse_capabilities(&d).unwrap().needs_gamma);
    }

    #[test]
    fn the_area_is_the_whole_width_in_steps_of_eight_pixels() {
        let c = parse_capabilities(&page()).unwrap();
        let a = Area::new(&c, 300);
        assert_eq!((a.width, a.height), (2600, 4457));
        let a = Area::new(&c, 150);
        assert_eq!((a.width, a.height), (1296, 2228));
    }

    #[test]
    fn windows_match_the_ix500_capture() {
        // scan2drive's capture: 600 dpi, A4 (0x26c0 x 0x36d0), both sides, own gamma
        let a = Area {
            dpi: 600,
            width: 4960,
            height: 7016,
        };
        let w = windows(&a, &[Side::Front, Side::Back], true, ColorOrder::Rgb);
        let mut want = vec![0u8; 136];
        want[7] = 0x40;
        for (at, id) in [(8, 0x00), (72, 0x80)] {
            want[at] = id;
            want[at + 2..at + 6].copy_from_slice(&[0x02, 0x58, 0x02, 0x58]);
            want[at + 16..at + 18].copy_from_slice(&[0x26, 0xc0]);
            want[at + 20..at + 22].copy_from_slice(&[0x36, 0xd0]);
            want[at + 25..at + 27].copy_from_slice(&[0x05, 0x08]);
            want[at + 40..at + 43].copy_from_slice(&[0xc1, 0x80, 0x01]);
        }
        want[61] = 0xc0;
        // the capture has 0x26c3 and 0x36d1 here, three and one units more than the window
        want[64..66].copy_from_slice(&[0x26, 0xc0]);
        want[68..70].copy_from_slice(&[0x36, 0xd0]);
        assert_eq!(w, want);
        assert_eq!(
            windows(&a, &[Side::Front], false, ColorOrder::Rgb).len(),
            72
        );
        assert_eq!(cdb::set_window(136), [0x24, 0, 0, 0, 0, 0, 0, 0, 0x88, 0]);
    }

    #[test]
    fn modes_match_the_ix500_capture() {
        assert_eq!(buffer_mode(), [0, 0, 0, 0, 0x3a, 6, 0x80, 0xc0, 0, 0, 0, 0]);
        assert_eq!(
            double_feed_mode(false),
            [0, 0, 0, 0, 0x38, 6, 0, 0, 0, 0, 0, 0]
        );
        assert_eq!(double_feed_mode(true)[6], 0x90);
        // not from that capture: tried on an iX1600
        assert_eq!(
            page_length_mode(),
            [0, 0, 0, 0, 0x3c, 6, 0, 0x80, 0, 0xc0, 0, 0]
        );
        assert_eq!(cdb::mode_select(12), [0x15, 0x10, 0, 0, 0x0c, 0]);
        assert_eq!(
            cdb::image_ready(Side::Back, 252_960),
            [0xf1, 0x10, 0x80, 0, 0, 0, 0x03, 0xdc, 0x20, 0]
        );
    }

    #[test]
    fn the_gamma_table_changes_nothing() {
        let t = plain_gamma(8);
        assert_eq!(&t[..10], &[0, 0, 0x10, 0, 1, 0, 1, 0, 0, 0]);
        assert!((0..=255u8).eq(t[10..].iter().copied()));
        let t = plain_gamma(10);
        assert_eq!(
            (t.len(), t[10], t[13], t[14], t[1033]),
            (1034, 0, 0, 1, 255)
        );
    }

    #[test]
    fn the_quantisation_tables_are_in_zigzag_order() {
        let q = quantisation();
        assert_eq!(q.len(), 138);
        // 16 11 12 14 12 10 16 14 of the standard, a fifth each
        assert_eq!(&q[10..18], &[3, 2, 2, 3, 2, 2, 3, 3]);
        assert_eq!((q[73], q[137]), (20, 20));
        assert!(q[10..].iter().all(|&v| v > 0));
    }

    #[test]
    fn the_image_size_of_the_ix500_capture() {
        let mut d = [0u8; 32];
        d[2..4].copy_from_slice(&[0x13, 0x60]);
        d[6..8].copy_from_slice(&[0x1b, 0x68]);
        assert_eq!(parse_pixel_size(&d), Some((4960, 7016)));
        assert_eq!(parse_pixel_size(&d[..7]), None);
        assert_eq!(parse_pixel_size(&[0; 32]), None);
    }

    #[test]
    fn paper_is_bit_7_of_byte_3_clear() {
        assert_eq!(paper_loaded(&[0, 0, 0, 0x80]), Some(false));
        assert_eq!(paper_loaded(&[0, 0, 0, 0x04]), Some(true));
        assert_eq!(paper_loaded(&[0, 0, 0]), None);
    }

    #[test]
    fn models_by_usb_id() {
        assert_eq!(usb_model(0x04c5, 0x1632).unwrap().name, "ScanSnap iX1600");
        assert_eq!(usb_model(0x05ca, 0x03cb).unwrap().name, "ScanSnap iX1600");
        assert!(usb_model(0x04c5, 0x132b).unwrap().early);
        assert_eq!(usb_model(0x04c5, 0x0001), None);
        for m in USB_MODELS {
            for id in m.ids {
                assert_eq!(usb_model(id.0, id.1), Some(m), "ID used twice");
            }
        }
    }
}
