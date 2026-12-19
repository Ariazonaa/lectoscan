//! Scan modes: the E9 window block and the D4 mode block.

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
