//! Scan modes: the E9 window block and the D4 mode block.

use crate::model::{Blocks, Model};

/// A supported scan mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScanMode {
    /// Color, 300 dpi, duplex.
    Color300Duplex,
}

impl ScanMode {
    /// The 32-byte block sent with `E9`.
    pub fn window_block(self) -> [u8; 32] {
        let mut b = [0u8; 32];
        let head = [
            0x01, 0x2c, 0x01, 0x2c, 0x00, 0x00, 0x28, 0xd0, 0x00, 0x00, 0x45, 0xa4, 0x05,
        ];
        b[..head.len()].copy_from_slice(&head);
        b
    }

    /// The 80-byte block sent with `D4`.
    pub fn mode_block(self) -> [u8; 80] {
        let mut b = [0u8; 80];
        let head = [
            0x00, 0x03, 0x01, 0x01, 0xd0, 0x00, 0xc1, 0x80, 0x80, 0x80, 0x90, 0x80, 0x80, 0x00,
            0x80, 0x01,
        ];
        b[..16].copy_from_slice(&head);
        // 15 zero bytes at 16..31
        let mid = [0x30, 0x00, 0x10, 0x01, 0x2c, 0x01, 0x2c, 0x05, 0x82];
        b[31..40].copy_from_slice(&mid);
        // 4 zero bytes at 40..44
        b[44..50].copy_from_slice(&[0x28, 0xd0, 0x00, 0x00, 0x45, 0xa4]);
        b
    }
}

/// D4 byte that switches the scanner's double feed (multifeed) detection: `0xD0` ultrasonic, `0`
/// off. Source: the scansnack iX500 write-up (MIT, `docs/protocol-ix500.md`, "Scan parameters",
/// taken from ScanSnap Home's iX500 code); the iX1600's D4 from ScanSnap Home, whose default is
/// "Multifeed detection: ultrasonic", has `0xD0` there too. Switching it off was not tried on the
/// iX1600 yet.
pub const D4_DOUBLE_FEED: usize = 4;
/// The value of [`D4_DOUBLE_FEED`] for ultrasonic double feed detection.
pub const D4_DOUBLE_FEED_ULTRASONIC: u8 = 0xD0;

/// Color, resolution and sides of a scan.
///
/// The resolution goes to E9 bytes 0..4 and D4 bytes 34..38; 150, 200, 300 and 600 dpi were tested
/// live on the iX1600. Gray is not sent to the scanner (clearing D4 byte 14 still gave color in a
/// live test), so a gray scan arrives in color and must be converted on the host. Duplex is a
/// host-side choice too: the scanner always reads both sides, simplex drops the back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScanSettings {
    /// Color (`true`) or gray.
    pub color: bool,
    /// Resolution in dpi (150, 200, 300 or 600).
    pub dpi: u16,
    /// Keep the back side.
    pub duplex: bool,
    /// Let the scanner detect double feeds (ultrasonic): D4 byte 4 `0xD0` (as ScanSnap Home
    /// sends it) or `0` (see [`D4_DOUBLE_FEED`]).
    pub double_feed: bool,
}

impl ScanSettings {
    /// Color, 300 dpi, both sides: the verified mode.
    pub const DEFAULT: ScanSettings = ScanSettings {
        color: true,
        dpi: 300,
        duplex: true,
        double_feed: true,
    };

    /// Whether the scanner side of these settings was seen working on the iX1600.
    pub fn is_verified(&self) -> bool {
        matches!(self.dpi, 150 | 200 | 300 | 600)
    }

    /// Gray is produced on the host from the color scan.
    pub fn needs_gray_conversion(&self) -> bool {
        !self.color
    }

    /// The 32-byte block sent with `E9`.
    pub fn window_block(&self) -> [u8; 32] {
        let mut b = ScanMode::Color300Duplex.window_block();
        let d = self.dpi.to_be_bytes();
        b[0..4].copy_from_slice(&[d[0], d[1], d[0], d[1]]);
        b
    }

    /// The 80-byte block sent with `D4`.
    pub fn mode_block(&self) -> [u8; 80] {
        let mut b = ScanMode::Color300Duplex.mode_block();
        let d = self.dpi.to_be_bytes();
        b[34..38].copy_from_slice(&[d[0], d[1], d[0], d[1]]);
        if !self.double_feed {
            b[D4_DOUBLE_FEED] = 0;
        }
        b
    }
}

/// scansnack's iX1500 D4 template (`scanner.py` `_MODE_TEMPLATE`, gray 150 dpi as captured in
/// `tests/fixtures/captures/02_grayscale_simplex_normalquality.json`), zero-padded to 80 bytes.
const IX1500_MODE: [u8; 51] = [
    0x00, 0x03, 0x01, 0x01, 0xd0, 0x00, 0xc1, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x30,
    0x00, 0x10, 0x00, 0x96, 0x00, 0x96, 0x05, 0x81, 0x05, 0x00, 0x00, 0x00, 0x28, 0xd0, 0x00, 0x00,
    0x44, 0xdc, 0x04,
];

/// READ length of the iX1600 (every chunk).
pub const READ_LEN: u32 = 0x30_0000;

impl ScanSettings {
    /// The 32-byte `E9` block for `model`. The iX1600's is [`window_block`](Self::window_block)
    /// unchanged; the iX1500's has its own scan height (scansnack `scanner.py` `window_block`:
    /// dpi x/y, width, height in 1/1200 inch, `05`).
    pub fn window_block_for(&self, model: &Model) -> [u8; 32] {
        match model.blocks {
            Blocks::Ix1600 => self.window_block(),
            Blocks::Ix1500 => {
                let mut b = [0u8; 32];
                let d = self.dpi.to_be_bytes();
                b[0..4].copy_from_slice(&[d[0], d[1], d[0], d[1]]);
                b[4..8].copy_from_slice(&model.scan_width.to_be_bytes());
                b[8..12].copy_from_slice(&model.scan_height.to_be_bytes());
                b[12] = 0x05;
                b
            }
        }
    }

    /// The 80-byte `D4` block for `model`. The iX1600's is [`mode_block`](Self::mode_block)
    /// unchanged (colour always). The iX1500 is sent its colour or gray mode as scansnack does
    /// (`scanner.py` `mode_block`: byte 13 `80` for colour, bytes 34..38 the dpi, byte 40 `0a`
    /// for colour, `05` for gray); gray/150 and colour/600 match ScanSnap Home's captures, the
    /// rest is derived there. A gray page still arrives as a colour JPEG (protocol-ix1500.md,
    /// open question 11), so gray is made on the host either way. Double feed detection stays as
    /// scansnack's template has it (byte 4 `0xD0`, on) whatever `double_feed` says: scansnack
    /// names that byte only for the iX500 (see [`D4_DOUBLE_FEED`]), not for the iX1500.
    pub fn mode_block_for(&self, model: &Model) -> [u8; 80] {
        match model.blocks {
            Blocks::Ix1600 => self.mode_block(),
            Blocks::Ix1500 => {
                let mut b = [0u8; 80];
                b[..IX1500_MODE.len()].copy_from_slice(&IX1500_MODE);
                b[13] = if self.color { 0x80 } else { 0x00 };
                let d = self.dpi.to_be_bytes();
                b[34..38].copy_from_slice(&[d[0], d[1], d[0], d[1]]);
                b[40] = if self.color { 0x0a } else { 0x05 };
                b
            }
        }
    }

    /// Allocation length of each image `READ` for `model`. iX1600: [`READ_LEN`]. iX1500: as
    /// scansnack's `scanner.py` `read_len` (0x300000 for gray/150 and 0x20000 for colour/600
    /// from the captures, 0x20000 for everything else, accepted live for colour/300).
    pub fn read_len_for(&self, model: &Model) -> u32 {
        match model.blocks {
            Blocks::Ix1600 => READ_LEN,
            Blocks::Ix1500 if !self.color && self.dpi == 150 => 0x30_0000,
            Blocks::Ix1500 => 0x2_0000,
        }
    }
}

impl From<ScanMode> for ScanSettings {
    fn from(m: ScanMode) -> Self {
        m.settings()
    }
}

impl ScanMode {
    /// The settings this mode stands for.
    pub fn settings(self) -> ScanSettings {
        match self {
            ScanMode::Color300Duplex => ScanSettings::DEFAULT,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unhex(s: &str) -> Vec<u8> {
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect()
    }

    #[test]
    fn ix1600_blocks_for_the_model_are_the_old_ones() {
        use crate::model::IX1600;
        for color in [true, false] {
            for dpi in [150, 200, 300, 600] {
                for double_feed in [true, false] {
                    let s = ScanSettings {
                        color,
                        dpi,
                        duplex: true,
                        double_feed,
                    };
                    assert_eq!(s.window_block_for(&IX1600), s.window_block());
                    assert_eq!(s.mode_block_for(&IX1600), s.mode_block());
                    assert_eq!(s.read_len_for(&IX1600), 0x30_0000);
                }
            }
        }
    }

    #[test]
    fn ix1500_blocks_match_scansnacks_captures() {
        use crate::model::IX1500;
        // scansnack tests/fixtures/captures/04_color_simplex_bestquality.json
        let color600 = ScanSettings {
            color: true,
            dpi: 600,
            duplex: false,
            double_feed: true,
        };
        let mut e9 = unhex("02580258000028d0000044dc05");
        e9.resize(32, 0);
        assert_eq!(color600.window_block_for(&IX1500).to_vec(), e9);
        let mut d4 = unhex(
            "00030101d000c18080808080808000000000000000000000000000000000003000100258025805810a00000028d0000044dc04",
        );
        d4.resize(80, 0);
        assert_eq!(color600.mode_block_for(&IX1500).to_vec(), d4);
        assert_eq!(color600.read_len_for(&IX1500), 0x2_0000);
        // scansnack tests/fixtures/captures/02_grayscale_simplex_normalquality.json
        let gray150 = ScanSettings {
            color: false,
            dpi: 150,
            duplex: false,
            double_feed: true,
        };
        let mut e9 = unhex("00960096000028d0000044dc05");
        e9.resize(32, 0);
        assert_eq!(gray150.window_block_for(&IX1500).to_vec(), e9);
        let mut d4 = unhex(
            "00030101d000c18080808080800000000000000000000000000000000000003000100096009605810500000028d0000044dc04",
        );
        d4.resize(80, 0);
        assert_eq!(gray150.mode_block_for(&IX1500).to_vec(), d4);
        assert_eq!(gray150.read_len_for(&IX1500), 0x30_0000);
        assert_eq!(ScanSettings::DEFAULT.read_len_for(&IX1500), 0x2_0000);
        // double feed detection stays on as in the template: the byte is not documented there
        assert_eq!(color600.mode_block_for(&IX1500)[D4_DOUBLE_FEED], 0xD0);
        let off = ScanSettings {
            double_feed: false,
            ..color600
        };
        assert_eq!(
            off.mode_block_for(&IX1500),
            color600.mode_block_for(&IX1500)
        );
    }

    #[test]
    fn window_block_matches_notes() {
        let mut want = unhex("012c012c000028d0000045a405");
        want.resize(32, 0);
        assert_eq!(ScanMode::Color300Duplex.window_block().to_vec(), want);
    }

    #[test]
    fn mode_block_matches_notes() {
        let mut want = unhex("00030101d000c1808080908080008001");
        want.extend(unhex("000000000000000000000000000000"));
        want.extend(unhex("300010012c012c0582"));
        want.extend(unhex("00000000"));
        want.extend(unhex("28d0"));
        want.extend(unhex("0000"));
        want.extend(unhex("45a4"));
        want.resize(80, 0);
        assert_eq!(ScanMode::Color300Duplex.mode_block().to_vec(), want);
    }

    #[test]
    fn default_settings_equal_the_verified_mode() {
        let d = ScanSettings::DEFAULT;
        assert_eq!(d.window_block(), ScanMode::Color300Duplex.window_block());
        assert_eq!(d.mode_block(), ScanMode::Color300Duplex.mode_block());
        assert_eq!(ScanMode::Color300Duplex.settings(), d);
        assert!(d.is_verified());
    }

    #[test]
    fn gray_sends_the_color_blocks_and_needs_host_conversion() {
        // Live 2026-12-12: clearing byte 14 still gave color, so gray is not sent to the scanner.
        let g = ScanSettings {
            color: false,
            ..ScanSettings::DEFAULT
        };
        assert_eq!(g.mode_block(), ScanSettings::DEFAULT.mode_block());
        assert!(g.needs_gray_conversion());
        assert!(!ScanSettings::DEFAULT.needs_gray_conversion());
    }

    #[test]
    fn live_tested_resolutions_are_verified() {
        for dpi in [150, 200, 300, 600] {
            assert!(
                ScanSettings {
                    dpi,
                    ..ScanSettings::DEFAULT
                }
                .is_verified(),
                "{dpi}"
            );
        }
        assert!(
            !ScanSettings {
                dpi: 250,
                ..ScanSettings::DEFAULT
            }
            .is_verified()
        );
    }

    #[test]
    fn dpi_goes_into_both_blocks() {
        let s = ScanSettings {
            dpi: 600,
            ..ScanSettings::DEFAULT
        };
        assert_eq!(s.window_block()[..4], [0x02, 0x58, 0x02, 0x58]);
        assert_eq!(s.mode_block()[34..38], [0x02, 0x58, 0x02, 0x58]);
    }

    #[test]
    fn only_a_scanner_with_the_switch_gets_another_block() {
        use crate::ix500::{Variant, mode_block};
        use crate::model::{IX100, IX500, IX1500, IX1600};
        let block = |model: &Model, double_feed| {
            ScanSettings {
                double_feed,
                color: true,
                dpi: 300,
                duplex: true,
            }
            .mode_block_for(model)
        };
        for m in [&IX1600, &IX1500] {
            assert_eq!(block(m, true) != block(m, false), m.double_feed_switch);
        }
        for (m, v) in [(&IX500, Variant::Ix500), (&IX100, Variant::Ix100)] {
            let differs = mode_block(v, 300, true) != mode_block(v, 300, false);
            assert_eq!(differs, m.double_feed_switch, "{}", m.short);
        }
    }

    #[test]
    fn double_feed_detection_is_d4_byte_4() {
        // on: byte-identical to ScanSnap Home's block (ultrasonic)
        let on = ScanSettings::DEFAULT;
        assert!(on.double_feed);
        assert_eq!(on.mode_block()[D4_DOUBLE_FEED], D4_DOUBLE_FEED_ULTRASONIC);
        let off = ScanSettings {
            double_feed: false,
            ..ScanSettings::DEFAULT
        };
        let (a, b) = (on.mode_block(), off.mode_block());
        assert_eq!(b[D4_DOUBLE_FEED], 0);
        // nothing else changes, also not in the E9 block
        for i in (0..80).filter(|&i| i != D4_DOUBLE_FEED) {
            assert_eq!(a[i], b[i], "byte {i}");
        }
        assert_eq!(off.window_block(), on.window_block());
    }

    #[test]
    fn simplex_does_not_change_the_blocks() {
        let s = ScanSettings {
            duplex: false,
            ..ScanSettings::DEFAULT
        };
        assert_eq!(s.mode_block(), ScanSettings::DEFAULT.mode_block());
        assert_eq!(s.window_block(), ScanSettings::DEFAULT.window_block());
        assert!(
            s.is_verified(),
            "simplex only drops the back side on the host"
        );
    }
}
