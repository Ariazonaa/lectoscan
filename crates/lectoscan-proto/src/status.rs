//! Data part of the C2 status reply, and the Scan button notice some models send by UDP.

use std::net::Ipv4Addr;

use crate::frame::MAGIC;

/// Status data (bytes after the 40-byte reply header), byte 0 first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status(pub Vec<u8>);

impl Status {
    /// Paper is in the feeder: byte 3 bit 7 clear. False if data is too short.
    pub fn paper_loaded(&self) -> bool {
        self.0.len() >= 15 && self.0[3] & 0x80 == 0
    }

    /// Scan button pressed: byte 4 bit 0 or byte 14 bit 5.
    pub fn button_requested(&self) -> bool {
        self.0.len() >= 15 && (self.0[4] & 0x01 != 0 || self.0[14] & 0x20 != 0)
    }

    /// Job byte (byte 14); 0 if data is too short.
    pub fn job_byte(&self) -> u8 {
        self.0.get(14).copied().unwrap_or(0)
    }

    /// Double feed flag: byte 6 bit 0, in the layout of the Fujitsu "get hardware status" reply
    /// as the SANE `fujitsu` backend reads it (`get_GHS_double_feed`). Seen set on the iX1600
    /// (2026-12-21) after a sheet with a sticky note on it, with error code `0x55`, where
    /// ScanSnap Home said it detected an overlapping document; the flag stayed set after the
    /// job was released. False if data is too short.
    pub fn double_feed(&self) -> bool {
        self.0.get(6).is_some_and(|b| b & 0x01 != 0)
    }

    /// Error code (byte 7, same layout); 0 if data is too short.
    pub fn error_code(&self) -> u8 {
        self.0.get(7).copied().unwrap_or(0)
    }
}

/// Length of the Scan button notice.
pub const BUTTON_NOTICE_LEN: usize = 48;

/// A press of the Scan button, as the iX1500 reports it: a 48-byte UDP datagram to the host port
/// of the registration, sent three times 0.5 s apart with the same counter (scansnack
/// `docs/protocol-ix1500.md`, "Scan button on the touch panel"; `button.py`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ButtonNotice {
    /// Event counter (byte 16): one more per press, repeats carry the same value.
    pub counter: u8,
    /// The scanner's address (bytes 20..24).
    pub scanner_ip: Ipv4Addr,
}

/// Parses a Scan button notice: at least 48 bytes, `ssNR` at 4, u32 1 at 8 (scansnack
/// `button.py` `parse_notification`); `None` for anything else.
pub fn parse_button_notice(b: &[u8]) -> Option<ButtonNotice> {
    if b.len() < BUTTON_NOTICE_LEN || b[4..8] != MAGIC || b[8..12] != [0, 0, 0, 1] {
        return None;
    }
    Some(ButtonNotice {
        counter: b[16],
        scanner_ip: Ipv4Addr::new(b[20], b[21], b[22], b[23]),
    })
}

/// What a scanner's own message by UDP is about (u32 at 8, as [`parse_button_notice`]) and its
/// counter; `None` for anything else.
pub fn parse_notice(b: &[u8]) -> Option<(u32, u8)> {
    (b.len() >= BUTTON_NOTICE_LEN && b[4..8] == MAGIC)
        .then(|| (u32::from_be_bytes([b[8], b[9], b[10], b[11]]), b[16]))
}

/// Builds a Scan button notice (for the test scanner): u32 length 0x30, `ssNR`, u32 1, u32 0,
/// counter at 16, scanner IP at 20, MAC at 24.
pub fn button_notice(counter: u8, scanner_ip: Ipv4Addr, mac: [u8; 6]) -> [u8; BUTTON_NOTICE_LEN] {
    let mut b = [0u8; BUTTON_NOTICE_LEN];
    b[0..4].copy_from_slice(&(BUTTON_NOTICE_LEN as u32).to_be_bytes());
    b[4..8].copy_from_slice(&MAGIC);
    b[8..12].copy_from_slice(&1u32.to_be_bytes());
    b[16] = counter;
    b[20..24].copy_from_slice(&scanner_ip.octets());
    b[24..30].copy_from_slice(&mac);
    b
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn button_notice_round_trip() {
        let ip = Ipv4Addr::new(192, 0, 2, 50);
        let b = button_notice(7, ip, [2, 0, 0, 0, 0, 9]);
        assert_eq!(
            &b[0..12],
            &[0, 0, 0, 0x30, b's', b's', b'N', b'R', 0, 0, 0, 1]
        );
        assert_eq!(
            parse_button_notice(&b),
            Some(ButtonNotice {
                counter: 7,
                scanner_ip: ip
            })
        );
        assert_eq!(parse_button_notice(&b[..47]), None);
        let mut other = b;
        other[11] = 2;
        assert_eq!(parse_button_notice(&other), None, "not a button notice");
        let mut vens = b;
        vens[4..8].copy_from_slice(b"VENS");
        assert_eq!(parse_button_notice(&vens), None);
    }

    fn idle() -> Vec<u8> {
        let mut v = vec![0u8; 0x30];
        v[3] = 0x80;
        v
    }

    #[test]
    fn idle_status() {
        let s = Status(idle());
        assert!(!s.button_requested());
        assert!(!s.paper_loaded());
        assert_eq!(s.job_byte(), 0);
    }

    #[test]
    fn button_via_byte14() {
        let mut v = idle();
        v[14] = 0x20;
        let s = Status(v);
        assert!(s.button_requested());
        assert_eq!(s.job_byte(), 0x20);
    }

    #[test]
    fn button_via_byte4() {
        let mut v = idle();
        v[4] = 0x01;
        assert!(Status(v).button_requested());
    }

    #[test]
    fn paper_loaded_when_bit_clear() {
        let mut v = idle();
        v[3] = 0x00;
        assert!(Status(v).paper_loaded());
    }

    #[test]
    fn double_feed_bit_and_error_code() {
        let mut v = idle();
        assert!(!Status(v.clone()).double_feed());
        v[6] = 0x01;
        v[7] = 0x2a;
        let s = Status(v);
        assert!(s.double_feed());
        assert_eq!(s.error_code(), 0x2a);
        // other bits of byte 6 are not the double feed
        let mut w = idle();
        w[6] = 0xfe;
        assert!(!Status(w).double_feed());
        assert!(!Status(vec![0xff; 6]).double_feed());
        assert_eq!(Status(vec![0xff; 7]).error_code(), 0);
    }

    #[test]
    fn short_data() {
        let s = Status(vec![0x01; 14]);
        assert!(!s.button_requested());
        assert!(!s.paper_loaded());
        assert_eq!(s.job_byte(), 0);
        assert!(!Status(vec![]).paper_loaded());
    }
}
