//! Replies on the scan and control channels: SCSI status and data, sense data, INQUIRY, status
//! (C2), reply error codes and the JSON part of 0x41 replies.

#![no_main]

use libfuzzer_sys::fuzz_target;
use lectoscan_proto::Status;
use lectoscan_proto::control::{json_reply, registration_error, registration_ok, reply_error};
use lectoscan_proto::scsi::{parse_inquiry, parse_scsi_reply, parse_sense};

fuzz_target!(|data: &[u8]| {
    let r = parse_scsi_reply(data);
    assert_eq!(r.data.len(), data.len().saturating_sub(40));

    let s = Status(r.data.clone());
    let _ = (s.paper_loaded(), s.button_requested(), s.job_byte());
    let s = Status(data.to_vec());
    let _ = (s.paper_loaded(), s.button_requested(), s.job_byte());

    for d in [data, &r.data[..]] {
        if let Some(sense) = parse_sense(d) {
            assert!(sense.key <= 0x0f);
            let _ = (sense.is_feeder_empty(), sense.is_paper_jam(), sense.description());
        }
        if let Some(i) = parse_inquiry(d) {
            for f in [&i.vendor, &i.product, &i.revision] {
                assert!(f.bytes().all(|b| b.is_ascii_graphic() || b == b' '));
            }
            assert!(!i.product.is_empty());
        }
    }

    let _ = (reply_error(data), registration_error(data), registration_ok(data));
    if let Some(j) = json_reply(data) {
        assert!(j.len() < data.len());
        let _ = serde_json::from_slice::<serde_json::Value>(j);
    }
});
