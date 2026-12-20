//! `lectoscan capture analyse` and `capture redact`: pcap and pcapng files from anywhere.

#![no_main]

use libfuzzer_sys::fuzz_target;
use lectoscan_fuzz::capture::{analyse, net, pcap, redact};

fuzz_target!(|data: &[u8]| {
    let Ok(mut cap) = pcap::parse(data) else {
        return;
    };
    // a rewrite reads back with the same packets
    let again = pcap::parse(&cap.to_bytes(|_| true)).expect("own output readable");
    assert_eq!(again.packets.len(), cap.packets.len());

    // the documentation address as an extra scanner, so files without scanner ports get far too
    let extra = [[192, 0, 2, 41]];
    if let Ok(found) = net::scanners(&cap.packets, &extra) {
        let _ = analyse::analyse(&cap.packets, &found);
    }
    if let Ok((bytes, _)) = redact::redact(&mut cap, &extra) {
        pcap::parse(&bytes).expect("redacted copy readable");
    }
});
