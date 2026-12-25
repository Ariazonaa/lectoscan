//! Control channel: registration, JSON calls and command constants.

use std::net::Ipv4Addr;

use serde_json::Value;

use crate::model::JsonLength;

/// Registration command.
pub const CMD_REGISTER: u32 = 0x11;
/// Hello command; sent with extra field `[0, 0, 0, 1]`.
pub const CMD_HELLO: u32 = 0x12;
/// Name command.
pub const CMD_NAME: u32 = 0x13;
/// State command.
pub const CMD_STATE: u32 = 0x30;
/// JSON call command.
pub const CMD_JSON: u32 = 0x41;

/// JSON sub-call: announce start.
pub const SUB_ANNOUNCE_START: u16 = 0x0410;
/// JSON sub-call: announce.
pub const SUB_ANNOUNCE: u16 = 0x0210;
/// JSON sub-call: user list.
pub const SUB_USERS: u16 = 0x0100;
/// JSON sub-call: write the user and profile list (only in the pairing state).
pub const SUB_SET_USERS: u16 = 0x0110;
/// JSON sub-call: select profile.
pub const SUB_SELECT_PROFILE: u16 = 0x0610;
/// JSON sub-call: the profile selected on the panel (`{"profiles":[ … ], "version": …}`).
pub const SUB_PROFILES: u16 = 0x0200;

/// Length of the registration body.
pub const REGISTRATION_LEN: usize = 352;

/// Data for the registration body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Registration {
    /// Host IPv4 address.
    pub host_ip: Ipv4Addr,
    /// Host port the scanner connects back to.
    pub host_port: u16,
    /// 8-byte host id.
    pub host_id: [u8; 8],
    /// Local time: year, month, day, hour, minute, second.
    pub local_time: (u16, u8, u8, u8, u8, u8),
    /// Time-zone bias in seconds, minus the UTC offset (CET = -3600).
    pub tz_bias_s: i32,
}

/// Builds the 352-byte registration body (flag 0). Big endian.
pub fn registration_body(r: &Registration) -> [u8; REGISTRATION_LEN] {
    let mut b = [0u8; REGISTRATION_LEN];
    b[0..4].copy_from_slice(&[0x01, 0x00, 0x1e, 0x00]);
    b[12..16].copy_from_slice(&r.host_ip.octets());
    b[18..20].copy_from_slice(&r.host_port.to_be_bytes());
    let (y, mo, d, h, mi, s) = r.local_time;
    b[68..70].copy_from_slice(&y.to_be_bytes());
    b[70..75].copy_from_slice(&[mo, d, h, mi, s]);
    b[76..84].copy_from_slice(&r.host_id);
    b[84..88].copy_from_slice(&r.tz_bias_s.to_be_bytes());
    b
}

/// The registration body with flag 5, which puts the scanner into the pairing state
/// (C2 byte 16 = `e1`; only then is the user list writable).
pub fn pairing_body(r: &Registration) -> [u8; REGISTRATION_LEN] {
    let mut b = registration_body(r);
    b[4..8].copy_from_slice(&5u32.to_be_bytes());
    b
}

/// Registration error: this host is not the one selected on the touch panel.
pub const REG_NOT_SELECTED: u32 = 0xffff_fff9;
/// Registration error: the scanner is still in the pairing state.
pub const REG_STILL_PAIRING: u32 = 0xffff_fffc;

/// Checks a full server reply to a registration: no error code in bytes 8..12 and
/// status bytes 12..16 == `01 00 00 00`.
pub fn registration_ok(reply: &[u8]) -> bool {
    reply.len() >= 16
        && registration_error(reply).is_none()
        && reply[12..16] == [0x01, 0x00, 0x00, 0x00]
}

/// Error code of a registration reply (bytes 8..12), `None` when it is 0 or the reply is too short.
pub fn registration_error(reply: &[u8]) -> Option<u32> {
    reply_error(reply)
}

/// Error code of any server reply (bytes 8..12): `ffffffff` rejected, `fffffffe` wrong state,
/// `fffffff9` not selected on the panel. `None` when it is 0 or the reply is too short.
pub fn reply_error(reply: &[u8]) -> Option<u32> {
    let code = u32::from_be_bytes(reply.get(8..12)?.try_into().ok()?);
    (code != 0).then_some(code)
}

/// What a 0x41 reply says about the call itself (bytes 24..28, behind its number): an iX1600 puts
/// there why it did not take a list with a network folder, and leaves the code in the head (see
/// [`reply_error`]) at 0. `None` when it is 0 or the reply is too short.
pub fn call_error(reply: &[u8]) -> Option<u32> {
    let code = u32::from_be_bytes(reply.get(24..28)?.try_into().ok()?);
    (code != 0).then_some(code)
}

/// JSON of a 0x41 reply: after the 36-byte head, bounded by the LE length field at 32..36, which in
/// replies is the exact JSON length (requests count 16 more). `None` for short or error replies.
pub fn json_reply(reply: &[u8]) -> Option<&[u8]> {
    if reply.len() <= 36 || reply_error(reply).is_some() {
        return None;
    }
    let n = u32::from_le_bytes(reply[32..36].try_into().ok()?) as usize;
    // the field is the device's word: never more than was received (and no overflow on 32 bit)
    let end = reply.len().min(n.saturating_add(36));
    Some(&reply[36..end])
}

/// Builds the body of a JSON call (the caller wraps it with `CMD_JSON`), as ScanSnap Home sends it
/// to the iX1600.
pub fn json_call(sub: u16, json: Option<&str>) -> Vec<u8> {
    json_call_with(sub, json, JsonLength::PlusHeader)
}

/// Builds the body of a JSON call with the given meaning of the little-endian length field.
/// The big-endian field at 0 is always JSON length + 16 (16 without JSON).
pub fn json_call_with(sub: u16, json: Option<&str>, len: JsonLength) -> Vec<u8> {
    let json = json.map(str::as_bytes).unwrap_or_default();
    let n = u32::try_from(json.len() + 16).expect("json too large");
    let le = match len {
        // iX1600: JSON length + 16 here too (also 16 without JSON)
        JsonLength::PlusHeader => n,
        // iX1500: the JSON length itself (scansnack's pairing capture)
        JsonLength::Exact => n - 16,
    };
    let mut b = Vec::with_capacity(16 + json.len());
    b.extend_from_slice(&n.to_be_bytes());
    b.extend_from_slice(&sub.to_be_bytes());
    b.extend_from_slice(&[0; 10]);
    b.extend_from_slice(&le.to_le_bytes());
    b.extend_from_slice(json);
    b
}

/// The device name in a `0x13` reply (64 bytes from offset 16, NUL-terminated), e.g.
/// `iX1500-TEST000000` (scansnack `control.py` `device_name`); `None` when it is empty or the
/// reply too short. Any device can answer: bytes that are not printable ASCII become `?`.
pub fn device_name(reply: &[u8]) -> Option<String> {
    let field = reply.get(16..)?;
    let field = &field[..field.len().min(64)];
    let end = field.iter().position(|&c| c == 0).unwrap_or(field.len());
    let name: String = field[..end]
        .iter()
        .map(|&c| {
            if c.is_ascii_graphic() || c == b' ' {
                char::from(c)
            } else {
                '?'
            }
        })
        .collect();
    let name = name.trim();
    (!name.is_empty()).then(|| name.to_owned())
}

fn s(v: &str) -> String {
    Value::String(v.to_owned()).to_string()
}

/// JSON for `SUB_ANNOUNCE_START`.
pub fn announce_json(user_id: &str, host_ip: Ipv4Addr, host_port: u16) -> String {
    format!(
        "{{\"version\":1,\"function_level\":2,\"current_user_id\":{},\"host_address\":{},\"host_port\":{}}}",
        s(user_id),
        s(&host_ip.to_string()),
        host_port
    )
}

/// JSON for `SUB_SELECT_PROFILE`.
pub fn select_profile_json(prof_id: &str) -> String {
    format!("{{\"version\":1,\"prof_id\":{}}}", s(prof_id))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reg() -> Registration {
        Registration {
            host_ip: Ipv4Addr::new(192, 0, 2, 7),
            host_port: 55265,
            host_id: 0x1122334455667788u64.to_be_bytes(),
            local_time: (2026, 12, 12, 9, 8, 7),
            tz_bias_s: -3600,
        }
    }

    #[test]
    fn registration_layout() {
        let b = registration_body(&reg());
        assert_eq!(b.len(), 352);
        assert_eq!(b[0..4], [0x01, 0x00, 0x1e, 0x00]);
        assert_eq!(b[4..12], [0; 8]);
        assert_eq!(b[12..16], [192, 0, 2, 7]);
        assert_eq!(b[16..18], [0, 0]);
        assert_eq!(b[18..20], [0xd7, 0xe1]);
        assert_eq!(b[68..76], [0x07, 0xea, 12, 12, 9, 8, 7, 0]);
        assert_eq!(b[76..84], [0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88]);
        assert_eq!(b[84..88], [0xff, 0xff, 0xf1, 0xf0]);
        assert!(b[88..].iter().all(|&x| x == 0));
        assert!(b[20..68].iter().all(|&x| x == 0));
    }

    #[test]
    fn pairing_body_has_flag_5() {
        let r = Registration {
            host_ip: Ipv4Addr::new(192, 0, 2, 7),
            host_port: 55265,
            host_id: [0x11; 8],
            local_time: (2026, 12, 12, 22, 0, 0),
            tz_bias_s: -3600,
        };
        let b = pairing_body(&r);
        assert_eq!(b[4..8], [0, 0, 0, 5]);
        let mut plain = registration_body(&r);
        plain[4..8].copy_from_slice(&[0, 0, 0, 5]);
        assert_eq!(b, plain);
    }

    #[test]
    fn registration_ok_checks_status() {
        let mut r = vec![0u8; 16];
        r[12] = 1;
        assert!(registration_ok(&r));
        r[12] = 5;
        assert!(!registration_ok(&r));
        assert!(!registration_ok(&[0u8; 15]));
    }

    #[test]
    fn set_users_call_length_is_json_plus_16() {
        let b = json_call(SUB_SET_USERS, Some("{}"));
        assert_eq!(b[0..4], [0, 0, 0, 2 + 16]);
        assert_eq!(b[4..6], [0x01, 0x10]);
        assert_eq!(b[16..20], [2 + 16, 0, 0, 0]);
    }

    #[test]
    fn call_error_stands_behind_the_calls_number() {
        // an iX1600's answer to a list whose folder has a wrong password
        let mut r = [0u8; 36];
        r[3] = 0x24;
        r[4..8].copy_from_slice(b"ssNR");
        r[19] = 0x10;
        r[20..22].copy_from_slice(&[0x01, 0x10]);
        r[24..26].copy_from_slice(&[0x01, 0x01]);
        assert_eq!(reply_error(&r), None);
        assert_eq!(call_error(&r), Some(0x0101_0000));
        r[24..26].fill(0);
        assert_eq!(call_error(&r), None);
        assert_eq!(call_error(&r[..27]), None);
    }

    #[test]
    fn reply_error_on_short_reply() {
        let r = [
            0, 0, 0, 0x14, b's', b's', b'N', b'R', 0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0, 0, 0, 0, 0,
        ];
        assert_eq!(reply_error(&r), Some(0xffff_ffff));
        assert_eq!(json_reply(&r), None);
    }

    #[test]
    fn json_reply_returns_the_json() {
        let mut r = vec![0u8; 36];
        r[3] = 36 + 7;
        r[4..8].copy_from_slice(b"ssNR");
        // In replies the LE field at 32..36 is the exact JSON length (seen: 0x0d99 for 3481 bytes).
        r[32..36].copy_from_slice(&7u32.to_le_bytes());
        r.extend_from_slice(b"{\"a\":1}");
        r.extend_from_slice(b"tail");
        assert_eq!(json_reply(&r), Some(&b"{\"a\":1}"[..]));
        assert_eq!(reply_error(&r), None);
    }

    #[test]
    fn registration_error_code_in_bytes_8_to_12() {
        // Real reply when the host is not selected on the panel: 01000000 at 12, fffffff9 at 8.
        let r = [
            0, 0, 0, 0x14, b's', b's', b'N', b'R', 0xff, 0xff, 0xff, 0xf9, 1, 0, 0, 0, 0, 0, 0, 0,
        ];
        assert!(!registration_ok(&r));
        assert_eq!(registration_error(&r), Some(REG_NOT_SELECTED));
        let mut ok = r;
        ok[8..12].copy_from_slice(&[0; 4]);
        assert!(registration_ok(&ok));
        assert_eq!(registration_error(&ok), None);
    }

    #[test]
    fn json_call_without_json() {
        let mut want = vec![0, 0, 0, 0x10, 0x01, 0x00];
        want.extend([0u8; 10]);
        want.extend([0x10, 0, 0, 0]);
        assert_eq!(json_call(0x0100, None), want);
    }

    #[test]
    fn exact_length_calls_as_scansnap_home_sends_them_to_the_ix1500() {
        // scansnack tests/fixtures/captures/01_pairing.json: 0x0100 without JSON
        assert_eq!(
            json_call_with(0x0100, None, JsonLength::Exact),
            [
                0, 0, 0, 0x10, 0x01, 0x00, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0
            ]
        );
        // 0x0210 in that capture: BE 177, LE 161 for 161 bytes of JSON
        let json = "x".repeat(161);
        let b = json_call_with(0x0210, Some(&json), JsonLength::Exact);
        assert_eq!(b[0..4], 177u32.to_be_bytes());
        assert_eq!(b[16..20], 161u32.to_le_bytes());
        assert_eq!(
            json_call_with(0x0610, Some("{}"), JsonLength::PlusHeader),
            json_call(0x0610, Some("{}"))
        );
    }

    #[test]
    fn device_name_from_the_0x13_reply() {
        let mut r = vec![0u8; 112];
        r[0..4].copy_from_slice(&112u32.to_be_bytes());
        r[4..8].copy_from_slice(b"ssNR");
        r[16..33].copy_from_slice(b"iX1500-TEST000000");
        assert_eq!(device_name(&r).as_deref(), Some("iX1500-TEST000000"));
        assert_eq!(device_name(&[0u8; 112]), None, "all zero: no name");
        assert_eq!(device_name(&r[..16]), None);
        r[16] = 0x1b;
        assert_eq!(device_name(&r).as_deref(), Some("?X1500-TEST000000"));
    }

    #[test]
    fn json_call_with_json() {
        // Both length fields are JSON length + 16, as in every 0x41 frame ScanSnap Home sends.
        let b = json_call(0x0610, Some("{\"a\":1}"));
        assert_eq!(b[0..4], [0, 0, 0, 7 + 16]);
        assert_eq!(b[4..6], [0x06, 0x10]);
        assert_eq!(b[16..20], [7 + 16, 0, 0, 0]);
        assert_eq!(&b[20..], b"{\"a\":1}");
        assert_eq!(b.len(), 27);
    }

    #[test]
    fn announce_exact() {
        assert_eq!(
            announce_json("u1", Ipv4Addr::new(192, 0, 2, 7), 55265),
            r#"{"version":1,"function_level":2,"current_user_id":"u1","host_address":"192.0.2.7","host_port":55265}"#
        );
    }

    #[test]
    fn select_profile_exact_and_escaped() {
        assert_eq!(select_profile_json("p1"), r#"{"version":1,"prof_id":"p1"}"#);
        assert_eq!(
            select_profile_json("a\"b\\c"),
            r#"{"version":1,"prof_id":"a\"b\\c"}"#
        );
    }
}
