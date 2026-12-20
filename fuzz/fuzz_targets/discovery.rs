//! Discovery replies (UDP 52217): any device on the network can send them.

#![no_main]

use std::net::Ipv4Addr;

use libfuzzer_sys::fuzz_target;
use lectoscan_net::merge;
use lectoscan_proto::probe::{parse_discovery_reply, parse_probe_reply};

fn printable(s: &str) -> bool {
    s.bytes().all(|b| b.is_ascii_graphic() || b == b' ')
}

fuzz_target!(|data: &[u8]| {
    if let Some(p) = parse_probe_reply(data) {
        assert!(printable(&p.model));
    }
    let Some(d) = parse_discovery_reply(data) else {
        assert!(data.len() < 4);
        return;
    };
    assert_eq!(d.raw, data);
    assert!(d.model.as_deref().is_none_or(printable));
    assert!(printable(&d.tag_text()));
    let _ = (d.dialect(), d.supported(), d.better_than(&d));

    // the same reply from two addresses and a cut-off copy: merged per address
    let mut cut = data.to_vec();
    cut.truncate(data.len() / 2);
    let mut replies = vec![
        (Ipv4Addr::new(192, 0, 2, 41), d.clone()),
        (Ipv4Addr::new(192, 0, 2, 42), d.clone()),
    ];
    if let Some(c) = parse_discovery_reply(&cut) {
        replies.push((Ipv4Addr::new(192, 0, 2, 41), c));
    }
    let found = merge(replies);
    assert_eq!(found.len(), 2);
});
