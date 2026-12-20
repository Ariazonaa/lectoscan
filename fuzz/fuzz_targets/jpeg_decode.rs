//! Decoding a received page as the app does before cropping, blank-page check and grey: a crafted
//! JPEG must fail cleanly and stay within the image crate's memory limit (run with
//! `-rss_limit_mb=2048`).

#![no_main]

use libfuzzer_sys::fuzz_target;
use lectoscan_doc::page::decode;

fuzz_target!(|data: &[u8]| {
    if let Ok(img) = decode(data) {
        assert!(u64::from(img.width()) * u64::from(img.height()) * 3 <= 512 << 20);
    }
});
