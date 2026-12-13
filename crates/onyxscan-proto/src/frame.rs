//! ssNR framing of the ScanSnap Wi-Fi protocol. Big endian throughout.

use thiserror::Error;

/// Magic bytes at offset 4 of every frame.
pub const MAGIC: [u8; 4] = *b"ssNR";
/// Length of the client header.
pub const CLIENT_HEADER: usize = 32;
/// Length of the smallest valid server frame (its header).
pub const SERVER_HEADER: usize = 16;
/// Largest accepted frame length (64 MiB).
pub const MAX_FRAME: u32 = 1 << 26;

/// Magic bytes of the known ScanSnap network dialects: `ssNR` (iX1500, iX1600), `VENS` (iX1300,
/// iX500, iX100) and `V2ss` (sent by ScanSnap Home; the model answering it is unknown).
pub const DIALECT_MAGICS: [[u8; 4]; 3] = [*b"ssNR", *b"VENS", *b"V2ss"];

/// Splits a recorded byte stream into the complete frames of any known dialect, in order.
///
/// Returns the byte ranges of the frames and the offset where splitting stopped: the end of the
/// buffer, the start of an incomplete last frame, or the first bytes that are not a frame.
pub fn frame_spans(buf: &[u8]) -> (Vec<std::ops::Range<usize>>, usize) {
    let mut spans = Vec::new();
    let mut pos = 0;
    while let Some(head) = buf.get(pos..pos + 8) {
        let length = u32::from_be_bytes([head[0], head[1], head[2], head[3]]);
        if !DIALECT_MAGICS.iter().any(|m| head[4..8] == *m)
            || (length as usize) < SERVER_HEADER
            || length > MAX_FRAME
            || buf.len() - pos < length as usize
        {
            break;
        }
        spans.push(pos..pos + length as usize);
        pos += length as usize;
    }
    (spans, pos)
}

/// Framing error on the receive side.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum FrameError {
    /// Bytes 4..8 are not `ssNR`.
    #[error("not an ssNR frame (bad magic)")]
    BadMagic,
    /// Length field is below the header size or above 64 MiB.
    #[error("invalid frame length {0}")]
    BadLength(u32),
}

/// Builds a client frame: 32-byte header followed by `body`.
///
/// Header: u32 total length (incl. header), `ssNR`, u32 command, u32 0,
/// 6 bytes host MAC, u16 0, 4 bytes `extra`, u32 0.
pub fn client_frame(command: u32, body: &[u8], host_mac: [u8; 6], extra: [u8; 4]) -> Vec<u8> {
    let total = u32::try_from(CLIENT_HEADER + body.len()).expect("frame body too large");
    let mut f = Vec::with_capacity(CLIENT_HEADER + body.len());
    f.extend_from_slice(&total.to_be_bytes());
    f.extend_from_slice(&MAGIC);
    f.extend_from_slice(&command.to_be_bytes());
    f.extend_from_slice(&[0; 4]);
    f.extend_from_slice(&host_mac);
    f.extend_from_slice(&[0; 2]);
    f.extend_from_slice(&extra);
    f.extend_from_slice(&[0; 4]);
    f.extend_from_slice(body);
    f
}

/// Reassembles frames from a byte stream (split or joined arbitrarily).
#[derive(Debug, Default)]
pub struct FrameReader {
    buf: Vec<u8>,
}

impl FrameReader {
    /// Appends received bytes.
    pub fn push(&mut self, data: &[u8]) {
        self.buf.extend_from_slice(data);
    }

    /// Returns the next complete frame, or `None` if more bytes are needed.
    pub fn next_frame(&mut self) -> Result<Option<Vec<u8>>, FrameError> {
        if self.buf.len() < 8 {
            return Ok(None);
        }
        if self.buf[4..8] != MAGIC {
            return Err(FrameError::BadMagic);
        }
        let length = u32::from_be_bytes([self.buf[0], self.buf[1], self.buf[2], self.buf[3]]);
        if (length as usize) < SERVER_HEADER || length > MAX_FRAME {
            return Err(FrameError::BadLength(length));
        }
        let length = length as usize;
        if self.buf.len() < length {
            return Ok(None);
        }
        Ok(Some(self.buf.drain(..length).collect()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_frame_header() {
        let f = client_frame(0x11, &[1; 352], [0; 6], [0; 4]);
        assert_eq!(f.len(), 384);
        assert_eq!(&f[..8], &[0, 0, 1, 0x80, b's', b's', b'N', b'R']);
        assert_eq!(&f[8..12], &[0, 0, 0, 0x11]);
    }

    fn server_frame(total: u32, tag: u8) -> Vec<u8> {
        let mut f = Vec::new();
        f.extend_from_slice(&total.to_be_bytes());
        f.extend_from_slice(&MAGIC);
        f.resize(total as usize, tag);
        f
    }

    #[test]
    fn reader_handles_split_and_joined() {
        let a = server_frame(16, 0xa);
        let b = server_frame(24, 0xb);
        let mut r = FrameReader::default();
        let mut joined = a.clone();
        joined.extend_from_slice(&b[..5]);
        r.push(&joined);
        assert_eq!(r.next_frame().unwrap(), Some(a));
        assert_eq!(r.next_frame().unwrap(), None);
        r.push(&b[5..]);
        assert_eq!(r.next_frame().unwrap(), Some(b));
        assert_eq!(r.next_frame().unwrap(), None);
    }

    #[test]
    fn reader_rejects_bad_magic() {
        let mut f = server_frame(32, 0);
        f[4..8].copy_from_slice(b"XXXX");
        let mut r = FrameReader::default();
        r.push(&f);
        assert_eq!(r.next_frame(), Err(FrameError::BadMagic));
    }

    #[test]
    fn client_frame_places_mac_and_extra() {
        let f = client_frame(1, &[], [0x0a, 0x0b, 0x0c, 0x0d, 0x0e, 0x0f], [192, 0, 2, 2]);
        assert_eq!(f[16..22], [0x0a, 0x0b, 0x0c, 0x0d, 0x0e, 0x0f]);
        assert_eq!(f[24..28], [192, 0, 2, 2]);
    }

    #[test]
    fn spans_handle_partial_joined_and_other_dialects() {
        let a = client_frame(1, b"xxxxxxxxxx", [0; 6], [0; 4]);
        let mut b = server_frame(24, 0xb);
        b[4..8].copy_from_slice(b"VENS");
        let mut buf = a.clone();
        buf.extend_from_slice(&b);
        buf.extend_from_slice(&a[..5]);
        let (spans, end) = frame_spans(&buf);
        assert_eq!(spans, vec![0..a.len(), a.len()..a.len() + 24]);
        assert_eq!(end, a.len() + 24, "incomplete tail stays");
    }

    #[test]
    fn spans_stop_at_garbage() {
        let mut buf = server_frame(16, 0);
        buf.extend_from_slice(&[0, 0, 0, 0x20, b'X', b'X', b'X', b'X']);
        buf.resize(16 + 32, 0);
        let (spans, end) = frame_spans(&buf);
        assert_eq!((spans.len(), spans[0].end, end), (1, 16, 16));
        assert_eq!(frame_spans(&[0, 0, 0, 15, b's', b's', b'N', b'R']).1, 0);
    }

    #[test]
    fn reader_rejects_bad_lengths() {
        let mut short = FrameReader::default();
        short.push(&[0, 0, 0, 15, b's', b's', b'N', b'R']);
        assert_eq!(short.next_frame(), Err(FrameError::BadLength(15)));
        let mut huge = FrameReader::default();
        huge.push(&[0x04, 0, 0, 1, b's', b's', b'N', b'R']);
        assert_eq!(huge.next_frame(), Err(FrameError::BadLength(0x0400_0001)));
    }
}
