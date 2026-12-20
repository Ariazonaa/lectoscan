//! Frames from the scanner: splitting recorded streams and reassembling received bytes.

#![no_main]

use libfuzzer_sys::fuzz_target;
use lectoscan_proto::frame::{FrameReader, MAX_FRAME, SERVER_HEADER, client_frame, frame_spans};

fuzz_target!(|data: &[u8]| {
    let (spans, end) = frame_spans(data);
    let mut at = 0;
    for s in &spans {
        assert_eq!(s.start, at);
        assert!(s.len() >= SERVER_HEADER && s.end <= data.len());
        at = s.end;
    }
    assert_eq!(at, end);

    // the same bytes as they might arrive: in pieces of a size set by the first byte
    let step = usize::from(data.first().copied().unwrap_or(1)).max(1);
    let mut r = FrameReader::default();
    let mut seen = 0;
    'outer: for piece in data.chunks(step) {
        r.push(piece);
        loop {
            match r.next_frame() {
                Ok(Some(f)) => {
                    assert!(f.len() >= SERVER_HEADER && f.len() <= MAX_FRAME as usize);
                    assert_eq!(&f[..], &data[seen..seen + f.len()]);
                    seen += f.len();
                }
                Ok(None) => break,
                Err(_) => break 'outer,
            }
        }
    }

    // a client frame around the input reads back unchanged, however it is cut
    if data.len() < 1 << 16 {
        let f = client_frame(1, data, [2, 0, 0, 0, 0, 1], [192, 0, 2, 2]);
        let mut r = FrameReader::default();
        for piece in f.chunks(step) {
            r.push(piece);
        }
        assert_eq!(r.next_frame(), Ok(Some(f)));
        assert_eq!(r.next_frame(), Ok(None));
    }
});
