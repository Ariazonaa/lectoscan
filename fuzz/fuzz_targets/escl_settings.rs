//! `ScanSettings` that an eSCL (AirScan) client posts to the service: any device on the local
//! network can send them.

#![no_main]

use libfuzzer_sys::fuzz_target;
use lectoscan_escl::xml::{RESOLUTIONS, parse_settings, resolution};

fuzz_target!(|data: &[u8]| {
    if let Some(n) = data.get(..4) {
        let asked = u32::from_le_bytes([n[0], n[1], n[2], n[3]]);
        assert!(RESOLUTIONS.contains(&resolution(asked)));
    }
    let Ok(body) = std::str::from_utf8(data) else {
        return;
    };
    if let Ok(r) = parse_settings(body) {
        assert!(RESOLUTIONS.contains(&r.dpi));
        let _ = r.format.mime();
    }
});
