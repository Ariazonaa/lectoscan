//! Data part of the C2 status reply.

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
    /// as the SANE `fujitsu` backend reads it (`get_GHS_double_feed`). That layout matches what
    /// was seen on the iX1600 for the feeder (byte 3 bit 7) and the button (byte 4 bit 0); the
    /// bit itself was not seen set yet. False if data is too short.
    pub fn double_feed(&self) -> bool {
        self.0.get(6).is_some_and(|b| b & 0x01 != 0)
    }

    /// Error code (byte 7, same layout); 0 if data is too short.
    pub fn error_code(&self) -> u8 {
        self.0.get(7).copied().unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
