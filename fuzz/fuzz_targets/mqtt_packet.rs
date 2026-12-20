//! Packets from an MQTT broker (any server the user enters, or one on the network that answers
//! in its place): reading packets off the stream with their length, and PUBLISH bodies. Also
//! builds the packets Lectoscan sends with made-up fields and reads them back.

#![no_main]

use std::time::Duration;

use libfuzzer_sys::fuzz_target;
use lectoscan_automation::mqtt::client::{
    Incoming, MAX_PACKET, Options, connect_packet, decode, publish_packet, read_packet,
    subscribe_packet,
};
use lectoscan_fuzz::{block_on, split};

fuzz_target!(|data: &[u8]| {
    // the stream as the broker sends it: packet after packet until one is broken or cut
    let mut rest = data;
    while let Ok((first, body)) = block_on(read_packet(&mut rest)) {
        assert!(body.len() <= MAX_PACKET);
        let Ok(Incoming::Publish {
            topic,
            payload,
            retain,
            qos,
            id,
        }) = decode(first, &body)
        else {
            continue;
        };
        assert!(qos <= 3);
        assert_eq!(id.is_some(), qos > 0);
        assert!(topic.len() + payload.len() + 2 <= body.len());
        // what was read is written the same way again (QoS 0 and 1, the ones Lectoscan sends)
        if qos <= 1 {
            let again = publish_packet(&topic, &payload, retain, id).expect("fits");
            let mut r = &again[..];
            let (f, b) = block_on(read_packet(&mut r)).expect("own packet reads back");
            assert!(r.is_empty());
            assert_eq!(
                decode(f, &b).expect("own packet decodes"),
                Incoming::Publish {
                    topic,
                    payload,
                    retain,
                    qos,
                    id
                }
            );
        }
    }

    // the packets Lectoscan writes, with any text in their fields
    let (head, tail) = split(data, 64);
    let tail = &tail[..tail.len().min(60_000)];
    let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
    let (a, b) = split(head, head.len() / 2);
    let o = Options {
        host: "192.0.2.5".into(),
        port: 1883,
        tls: None,
        client_id: text(a),
        user: (!b.is_empty()).then(|| text(b)),
        password: (b.len() > 3).then(|| text(&b[3..])),
        will: Some((text(a), tail.to_vec(), head.first().is_some_and(|x| x & 1 == 1))),
        keep_alive: Duration::from_secs(u64::from(head.first().copied().unwrap_or(30))),
    };
    for p in [
        connect_packet(&o),
        subscribe_packet(7, &[text(a), text(b)]),
        publish_packet(&text(a), tail, false, None),
    ] {
        let p = p.expect("short fields fit");
        let mut r = &p[..];
        let (_, body) = block_on(read_packet(&mut r)).expect("own packet reads back");
        assert!(r.is_empty());
        assert!(body.len() + 2 <= p.len());
    }
});
