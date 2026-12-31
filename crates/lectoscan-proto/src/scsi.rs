//! SCSI tunnel on the scan channel: request/reply bodies, sense data, CDBs.

/// Side of a sheet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    /// Front side.
    Front,
    /// Back side.
    Back,
}

/// Builds the body of a scan-channel request (command 1): `u32 cdb_len`,
/// `u32 in_len`, `u32 out_len`, 4 zero bytes, CDB padded to 16 bytes, then `out`.
///
/// # Panics
/// If `cdb` is empty or longer than 16 bytes.
pub fn scsi_request(cdb: &[u8], in_len: u32, out: &[u8]) -> Vec<u8> {
    assert!(
        !cdb.is_empty() && cdb.len() <= 16,
        "CDB must be 1..=16 bytes"
    );
    let out_len = u32::try_from(out.len()).expect("out data too large");
    let mut b = Vec::with_capacity(32 + out.len());
    b.extend_from_slice(&(cdb.len() as u32).to_be_bytes());
    b.extend_from_slice(&in_len.to_be_bytes());
    b.extend_from_slice(&out_len.to_be_bytes());
    b.extend_from_slice(&[0; 4]);
    b.extend_from_slice(cdb);
    b.resize(32, 0);
    b.extend_from_slice(out);
    b
}

/// SCSI reply: status and data of a scan-channel reply frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScsiReply {
    /// SCSI status (frame bytes 12..16); 2 = CHECK CONDITION.
    pub status: u32,
    /// Data after the 40-byte reply header.
    pub data: Vec<u8>,
}

/// Parses a reply frame. Missing bytes yield status 0 and empty data.
pub fn parse_scsi_reply(frame: &[u8]) -> ScsiReply {
    let status = frame
        .get(12..16)
        .map_or(0, |b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]));
    let data = frame.get(40..).unwrap_or_default().to_vec();
    ScsiReply { status, data }
}

/// Fixed-format sense data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sense {
    /// Sense key (byte 2, low nibble).
    pub key: u8,
    /// Additional sense code (byte 12).
    pub asc: u8,
    /// Additional sense code qualifier (byte 13).
    pub ascq: u8,
    /// End-of-medium bit (byte 2, bit 6).
    pub eom: bool,
    /// Information field (bytes 3..7, big endian).
    pub info: u32,
}

impl Sense {
    /// Feeder empty: key 3, ASC 0x80, ASCQ 0x03; 0x30 is "not enough paper" in the list of codes of
    /// the SANE `fujitsu` backend.
    pub fn is_feeder_empty(&self) -> bool {
        self.key == 3 && self.asc == 0x80 && matches!(self.ascq, 0x03 | 0x30)
    }

    /// Busy for a moment, the same can be asked again: key 2 without more ("not ready"), or key 3,
    /// ASC 0x80 with ASCQ 0x13 (no image data yet) or 0x32 (paused), by that list.
    pub fn is_busy(&self) -> bool {
        match self.key {
            2 => self.asc == 0 && self.ascq == 0,
            3 => self.asc == 0x80 && matches!(self.ascq, 0x13 | 0x32),
            _ => false,
        }
    }

    /// Paper jam: key 3, ASC 0x80, ASCQ 0x01.
    pub fn is_paper_jam(&self) -> bool {
        self.key == 3 && self.asc == 0x80 && self.ascq == 0x01
    }

    /// Cover open: key 3, ASC 0x80, ASCQ 0x02. An iX1600 answered it when its cover was opened
    /// during a scan to free a sheet.
    pub fn is_cover_open(&self) -> bool {
        self.key == 3 && self.asc == 0x80 && self.ascq == 0x02
    }

    /// Double feed (two sheets pulled in at once): key 3, ASC 0x80, ASCQ 0x07. The code the
    /// SANE `fujitsu` backend's sense handler names "double feed" for the Fujitsu/PFU scanners
    /// and panelbeater lists for the iX1500. An iX1600 on USB answered it for a sheet with a
    /// sticky note on it; over Wi-Fi it only sets a bit in its status for that (see
    /// `docs/protocol/ix1600-notes.md`, "Double feed").
    pub fn is_double_feed(&self) -> bool {
        self.key == 3 && self.asc == 0x80 && self.ascq == 0x07
    }

    /// Stopped on the scanner: key 3, ASC 0x80, ASCQ 0x20. "Stop button" in the SANE `fujitsu`
    /// backend's sense handler; an iX1600 answered it when Stop was pressed on its panel.
    pub fn is_stopped(&self) -> bool {
        self.key == 3 && self.asc == 0x80 && self.ascq == 0x20
    }

    /// Wi-Fi is on, so nothing is scanned over USB: key 3, ASC 0x80, ASCQ 0x33. An iX1600 answers
    /// it to every feed until Wi-Fi is switched off on its panel, connected or not.
    pub fn is_wifi_on(&self) -> bool {
        self.key == 3 && self.asc == 0x80 && self.ascq == 0x33
    }

    /// Not ready to scan: key 3, ASC 0x80, ASCQ 0x31, "scanning disabled" in the SANE `fujitsu`
    /// backend. An iX1600 on USB answered it to the feed right after its cover was opened; a few
    /// seconds later the same scan went through.
    pub fn is_not_ready(&self) -> bool {
        self.key == 3 && self.asc == 0x80 && self.ascq == 0x31
    }

    /// A fault in the scanner itself: key 4, "hardware error" in the SCSI standard (motor, lamp,
    /// optics). Not seen on a ScanSnap yet; the code next to the text says more.
    pub fn is_fault(&self) -> bool {
        self.key == 4
    }

    /// Plain English text for the sense codes seen on the iX1600, `None` for unknown ones (the
    /// app shows its own translated texts).
    pub fn description(&self) -> Option<&'static str> {
        if self.is_paper_jam() {
            Some("paper jam: take the sheet out, then scan again")
        } else if self.is_cover_open() {
            Some("cover open: close it, then scan again")
        } else if self.is_double_feed() {
            Some("double feed: two sheets were pulled in at once")
        } else if self.is_feeder_empty() {
            Some("no paper in the feeder")
        } else if self.is_stopped() {
            Some("stopped on the scanner")
        } else if self.is_wifi_on() {
            Some(
                "the scanner does not scan over USB while its Wi-Fi is on: switch it off on the scanner",
            )
        } else if self.is_not_ready() {
            Some("the scanner is not ready yet: wait a moment, then scan again")
        } else if self.is_fault() {
            Some("fault in the scanner: switch it off and on, then scan again")
        } else {
            None
        }
    }
}

/// Parses sense data; `None` below 14 bytes.
pub fn parse_sense(data: &[u8]) -> Option<Sense> {
    if data.len() < 14 {
        return None;
    }
    Some(Sense {
        key: data[2] & 0x0F,
        asc: data[12],
        ascq: data[13],
        eom: data[2] & 0x40 != 0,
        info: u32::from_be_bytes([data[3], data[4], data[5], data[6]]),
    })
}

/// What the scanner names itself in its INQUIRY answer (standard layout, text fields trimmed).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inquiry {
    /// Vendor (bytes 8..16).
    pub vendor: String,
    /// Product, the model (bytes 16..32).
    pub product: String,
    /// Product revision, the firmware version (bytes 32..36).
    pub revision: String,
}

/// Parses standard INQUIRY data; `None` below 36 bytes or when the product field is empty.
/// Only the three name fields are read: the vendor-specific rest may hold the serial number.
pub fn parse_inquiry(data: &[u8]) -> Option<Inquiry> {
    if data.len() < 36 {
        return None;
    }
    let field = |r: std::ops::Range<usize>| -> String {
        data[r]
            .iter()
            .map(|&b| if b.is_ascii_graphic() { b as char } else { ' ' })
            .collect::<String>()
            .trim()
            .to_owned()
    };
    let product = field(16..32);
    if product.is_empty() {
        return None;
    }
    Some(Inquiry {
        vendor: field(8..16),
        product,
        revision: field(32..36),
    })
}

/// Allocation length of the page counter read (`D9`).
pub const COUNTERS_LEN: u32 = 0x20;

/// The scanner's page counters, as the `D9` read answers them (see
/// `docs/protocol/ix1600-notes.md`, "Page counters").
///
/// On the test device all three were equal, and ScanSnap Home showed the same number as its
/// "Total pages", so the first is taken as the total. Which of the other two counts the pages since
/// the roller set was changed and which since the last cleaning is not known yet (neither was ever
/// reset there): they keep neutral names until a reset tells them apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Counters {
    /// Pages scanned since the scanner was new (bytes 0..4).
    pub total: u32,
    /// Second counter (bytes 4..8): most likely the roller set or the cleaning counter.
    pub counter_b: u32,
    /// Third counter (bytes 8..12): most likely the other one of those two.
    pub counter_c: u32,
}

/// Parses the answer to the counter read: three big-endian u32 at the start; `None` below 12
/// bytes. Bytes after the third counter (20 zero bytes on the iX1600) are ignored.
pub fn parse_counters(data: &[u8]) -> Option<Counters> {
    let be = |o: usize| -> Option<u32> {
        let b = data.get(o..o + 4)?;
        Some(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    };
    Some(Counters {
        total: be(0)?,
        counter_b: be(4)?,
        counter_c: be(8)?,
    })
}

/// Command descriptor blocks, exactly as the scanner expects them.
/// The 8 bytes sent with [`cdb::acknowledge_error`]: the status error code at byte 3, the rest
/// zero, as ScanSnap Home sent them to the iX1600 after an overlap (error code `0x55`, the only
/// one seen; see `docs/protocol/ix1600-notes.md`, "Double feed").
pub fn acknowledge_block(error_code: u8) -> [u8; 8] {
    [0, 0, 0, error_code, 0, 0, 0, 0]
}

pub mod cdb {
    use super::Side;

    /// INQUIRY.
    pub fn inquiry() -> Vec<u8> {
        vec![0x12, 0x00, 0x00, 0x00, 0x60, 0x00]
    }
    /// INQUIRY for vital product data page 0xF0 (0x8B bytes, the iX1600's length).
    pub fn vpd_f0() -> Vec<u8> {
        vpd_f0_len(0x8B)
    }
    /// INQUIRY for vital product data page 0xF0 with allocation length `len` (iX1500: 0x90, per
    /// scansnack `scsi.py` `open_session`).
    pub fn vpd_f0_len(len: u8) -> Vec<u8> {
        vec![0x12, 0x01, 0xF0, 0x00, len, 0x00]
    }
    /// Vendor command E7.
    pub fn e7() -> Vec<u8> {
        vec![0xE7, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x0C, 0x00, 0x00]
    }
    /// Status poll (C2) with the given allocation length.
    pub fn status(alloc: u8) -> Vec<u8> {
        vec![0xC2, 0, 0, 0, 0, 0, 0, 0, alloc, 0]
    }
    /// Opens a session (D5); `first` is set for the first one.
    pub fn open_session(first: bool) -> Vec<u8> {
        vec![0xD5, 0x00, 0x00, u8::from(first), 0x08, 0x08]
    }
    /// Vendor command F1 (new on the iX1600).
    pub fn f1() -> Vec<u8> {
        vec![0xF1, 0x0F, 0x01, 0, 0, 0, 0, 0, 0, 0]
    }
    /// Start (D8).
    pub fn start() -> Vec<u8> {
        vec![0xD8, 0, 0, 0, 0, 0]
    }
    /// Set window (E9), 32 bytes out.
    pub fn set_window() -> Vec<u8> {
        vec![0xE9, 0, 0, 0, 0, 0, 0, 0x20, 0, 0]
    }
    /// Set mode (D4), 80 bytes out.
    pub fn set_mode() -> Vec<u8> {
        vec![0xD4, 0, 0, 0, 0x50, 0]
    }
    /// Feed a sheet (E0).
    pub fn feed() -> Vec<u8> {
        vec![0xE0, 0, 0, 0, 0, 0]
    }
    /// READ(10) of image chunk `chunk` for `side`, 0x300000 bytes (the iX1600's length).
    pub fn read(side: Side, chunk: u8) -> Vec<u8> {
        read_len(side, chunk, crate::mode::READ_LEN)
    }
    /// READ(10) of image chunk `chunk` for `side` with a 24-bit allocation length (scansnack
    /// `scanner.py` `_read_cdb`).
    pub fn read_len(side: Side, chunk: u8, len: u32) -> Vec<u8> {
        let (a, b) = match side {
            Side::Front => (0x00, 0x00),
            Side::Back => (0x80, 0x01),
        };
        let l = len.min(0xff_ffff).to_be_bytes();
        vec![0x28, 0, 0, 0x02, 0, a, l[1], l[2], l[3], 0, b, chunk]
    }
    /// READ(10) of the 32-byte image info block for `side`.
    pub fn image_info(side: Side) -> Vec<u8> {
        let a = match side {
            Side::Front => 0x00,
            Side::Back => 0x80,
        };
        vec![0x28, 0, 0x80, 0, 0, a, 0, 0, 0x20, 0, 0, 0]
    }
    /// READ(10) of the image info block for `side` with the side also in byte 10, as scansnack
    /// reads it on the iX1500 (`scanner.py` `_info_cdb`); the front's is [`image_info`]'s.
    pub fn image_info_of(side: Side) -> Vec<u8> {
        let mut c = image_info(side);
        c[10] = u8::from(side == Side::Back);
        c
    }
    /// REQUEST SENSE.
    pub fn request_sense() -> Vec<u8> {
        vec![0x03, 0, 0, 0, 0x12, 0]
    }
    /// Vendor command EE, 8 bytes out (see [`super::acknowledge_block`]): what ScanSnap Home
    /// sends to the iX1600 after a sheet whose status showed a double feed, before it asks the
    /// user how to go on. Not sent otherwise.
    pub fn acknowledge_error() -> Vec<u8> {
        vec![0xEE, 0, 0, 0, 0x08, 0]
    }
    /// Releases the session (D6).
    pub fn release() -> Vec<u8> {
        vec![0xD6, 0, 0, 0, 0, 0]
    }
    /// Reads the page counters (D9), 32 bytes in.
    pub fn counters() -> Vec<u8> {
        vec![0xD9, 0, 0, 0, super::COUNTERS_LEN as u8, 0]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inquiry_names_model_and_firmware_only() {
        let mut d = vec![0u8; 0x60];
        d[8..16].copy_from_slice(b"VENDOR  ");
        d[16..32].copy_from_slice(b"Model X1        ");
        d[32..36].copy_from_slice(b"1A00");
        d[36..44].copy_from_slice(b"SERIAL01");
        let i = parse_inquiry(&d).unwrap();
        assert_eq!(i.vendor, "VENDOR");
        assert_eq!(i.product, "Model X1");
        assert_eq!(i.revision, "1A00");
        assert!(parse_inquiry(&d[..35]).is_none());
        assert!(
            parse_inquiry(&[0u8; 36]).is_none(),
            "an empty answer names nothing"
        );
    }

    fn hex(s: &str) -> Vec<u8> {
        (0..s.len() / 2)
            .map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap())
            .collect()
    }

    #[test]
    fn cdbs_match_notes() {
        assert_eq!(cdb::inquiry(), hex("120000006000"));
        assert_eq!(cdb::vpd_f0(), hex("1201f0008b00"));
        assert_eq!(cdb::e7(), hex("e70001000000000c0000"));
        assert_eq!(cdb::status(0x30), hex("c2000000000000003000"));
        assert_eq!(cdb::status(0x20), hex("c2000000000000002000"));
        assert_eq!(cdb::open_session(true), hex("d50000010808"));
        assert_eq!(cdb::open_session(false), hex("d50000000808"));
        assert_eq!(cdb::f1(), hex("f10f0100000000000000"));
        assert_eq!(cdb::start(), hex("d80000000000"));
        assert_eq!(cdb::set_window(), hex("e9000000000000200000"));
        assert_eq!(cdb::set_mode(), hex("d40000005000"));
        assert_eq!(cdb::feed(), hex("e00000000000"));
        assert_eq!(cdb::request_sense(), hex("030000001200"));
        assert_eq!(cdb::release(), hex("d60000000000"));
        assert_eq!(cdb::counters(), hex("d90000002000"));
    }

    #[test]
    fn ix1500_cdbs_from_scansnack() {
        // scsi.py open_session and scanner.py _read_cdb
        assert_eq!(cdb::vpd_f0_len(0x90), hex("1201f0009000"));
        assert_eq!(
            cdb::read_len(Side::Back, 2, 0x2_0000),
            hex("280000020080020000000102")
        );
        assert_eq!(
            cdb::read_len(Side::Front, 0, 0x30_0000),
            cdb::read(Side::Front, 0)
        );
        assert_eq!(
            cdb::image_info_of(Side::Front),
            cdb::image_info(Side::Front)
        );
        assert_eq!(
            cdb::image_info_of(Side::Back),
            hex("280080000080000020000100")
        );
    }

    #[test]
    fn counters_from_the_notes() {
        // the reply as captured: three times 2008, then 20 zero bytes
        let d = hex(&format!("{}{}", "000007d8".repeat(3), "00".repeat(20)));
        assert_eq!(d.len(), 32);
        assert_eq!(
            parse_counters(&d),
            Some(Counters {
                total: 2008,
                counter_b: 2008,
                counter_c: 2008
            })
        );
    }

    #[test]
    fn counters_keep_their_order() {
        let d = hex("0001e2400000000a000000ff");
        let c = parse_counters(&d).unwrap();
        assert_eq!((c.total, c.counter_b, c.counter_c), (123_456, 10, 255));
    }

    #[test]
    fn a_short_counter_reply_is_none() {
        assert_eq!(parse_counters(&[]), None);
        assert_eq!(parse_counters(&[0; 11]), None);
        assert!(parse_counters(&[0; 12]).is_some());
    }

    #[test]
    fn extra_bytes_after_the_counters_are_ignored() {
        let mut d = hex("000000010000000200000003");
        d.extend_from_slice(&[0xAA; 40]);
        let c = parse_counters(&d).unwrap();
        assert_eq!((c.total, c.counter_b, c.counter_c), (1, 2, 3));
    }

    #[test]
    fn read_and_image_info() {
        assert_eq!(cdb::read(Side::Front, 0), hex("280000020000300000000000"));
        assert_eq!(cdb::read(Side::Back, 0), hex("280000020080300000000100"));
        assert_eq!(cdb::read(Side::Front, 5)[11], 5);
        assert_eq!(
            cdb::image_info(Side::Front),
            hex("280080000000000020000000")
        );
        assert_eq!(cdb::image_info(Side::Back), hex("280080000080000020000000"));
    }

    #[test]
    fn request_layout() {
        let r = scsi_request(&cdb::status(0x30), 0x30, &[1, 2]);
        assert_eq!(&r[0..4], &10u32.to_be_bytes());
        assert_eq!(&r[4..8], &0x30u32.to_be_bytes());
        assert_eq!(&r[8..12], &2u32.to_be_bytes());
        assert_eq!(&r[12..16], &[0; 4]);
        assert_eq!(&r[16..26], cdb::status(0x30).as_slice());
        assert_eq!(&r[26..32], &[0; 6]);
        assert_eq!(&r[32..], &[1, 2]);
        assert_eq!(scsi_request(&cdb::feed(), 0, &[]).len(), 32);
    }

    #[test]
    fn reply_parsing() {
        let mut f = vec![0u8; 40];
        f[12..16].copy_from_slice(&2u32.to_be_bytes());
        f.extend_from_slice(&[9, 8, 7]);
        let r = parse_scsi_reply(&f);
        assert_eq!(r.status, 2);
        assert_eq!(r.data, vec![9, 8, 7]);
        let short = parse_scsi_reply(&[0; 10]);
        assert_eq!(short.status, 0);
        assert!(short.data.is_empty());
    }

    #[test]
    fn sense_eom() {
        let s = parse_sense(&hex("f00060002e57440a00000000000000000000")).unwrap();
        assert!(s.eom);
        assert_eq!(s.key, 0);
        assert_eq!(s.info, 0x002e_5744);
        assert!(!s.is_feeder_empty());
    }

    #[test]
    fn sense_cover_open() {
        let s = parse_sense(&hex("f00003000000000a00000000800200000000")).unwrap();
        assert!(s.is_cover_open());
        assert!(!s.is_paper_jam() && !s.is_feeder_empty() && !s.is_double_feed());
        assert_eq!(
            s.description(),
            Some("cover open: close it, then scan again")
        );
    }

    #[test]
    fn sense_double_feed() {
        let s = parse_sense(&hex("f00003000000000a00000000800700000000")).unwrap();
        assert!(s.is_double_feed());
        assert!(!s.is_paper_jam() && !s.is_feeder_empty() && !s.eom);
        assert_eq!(
            s.description(),
            Some("double feed: two sheets were pulled in at once")
        );
        let jam = parse_sense(&hex("f00003000000000a00000000800100000000")).unwrap();
        assert!(!jam.is_double_feed());
        // the same ASC/ASCQ with another sense key is not a double feed
        let other = parse_sense(&hex("f00004000000000a00000000800700000000")).unwrap();
        assert!(!other.is_double_feed());
    }

    #[test]
    fn sense_feeder_empty() {
        let s = parse_sense(&hex("f00003000000000a00000000800300000000")).unwrap();
        assert!(s.is_feeder_empty());
        assert!(!s.eom);
        assert_eq!((s.key, s.asc, s.ascq), (3, 0x80, 3));
        assert!(parse_sense(&[0; 13]).is_none());
    }
}
