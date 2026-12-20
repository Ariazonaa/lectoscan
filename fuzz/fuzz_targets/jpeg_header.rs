//! The JPEG frame header of received pages: reading the size and patching the height.

#![no_main]

use libfuzzer_sys::fuzz_target;
use lectoscan_proto::image::{fix_jpeg_height, jpeg_size};

fuzz_target!(|data: &[u8]| {
    // first four bytes: the height from the image info; the rest: the JPEG
    let (h, jpeg) = data.split_at(data.len().min(4));
    let mut hb = [0u8; 4];
    hb[..h.len()].copy_from_slice(h);
    let height = u32::from_be_bytes(hb);

    if let Some((w, h)) = jpeg_size(jpeg) {
        assert!(w > 0 && h > 0 && w <= 0xffff && h <= 0xffff);
    }
    let mut fixed = jpeg.to_vec();
    let changed = fix_jpeg_height(&mut fixed, height);
    assert_eq!(fixed.len(), jpeg.len(), "never changes the length");
    let diff = fixed.iter().zip(jpeg).filter(|(a, b)| a != b).count();
    assert!(diff <= 2, "only the two height bytes change");
    if !changed {
        assert_eq!(fixed, jpeg);
    }
});
