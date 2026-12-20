//! What a request to the local HTTP API carries before Lectoscan acts on it: the token in the
//! `Authorization` header and the JSON body of `POST /api/v1/scan`. The first byte says where the
//! header ends and the body begins.

#![no_main]

use libfuzzer_sys::fuzz_target;
use lectoscan_automation::api::{bearer, scan_request};
use lectoscan_automation::{same_token, token_ok};
use lectoscan_fuzz::split;

const TOKEN: &[u8] = b"0123456789abcdefghijKLMNOP";

fuzz_target!(|data: &[u8]| {
    let Some((&n, data)) = data.split_first() else {
        return;
    };
    let (header, body) = split(data, usize::from(n));

    if let Some(t) = bearer(header) {
        assert!(header[..7].eq_ignore_ascii_case(b"bearer "));
        // a piece of the header after the scheme
        let at = t.as_ptr() as usize - header.as_ptr() as usize;
        assert!(t.is_empty() || (at >= 7 && at + t.len() <= header.len()));
        assert_eq!(t, t.trim_ascii());
        assert!(same_token(t, t));
        assert_eq!(same_token(t, TOKEN), t == TOKEN);
        if let Ok(s) = std::str::from_utf8(t) {
            let _ = token_ok(s);
        }
    }

    match scan_request(body) {
        Ok(profile) => {
            // the name reads the same when sent again
            let again = serde_json::json!({ "profile": profile }).to_string();
            assert_eq!(scan_request(again.as_bytes()).as_deref(), Ok(profile.as_str()));
        }
        Err(e) => assert!(!e.is_empty()),
    }
});
