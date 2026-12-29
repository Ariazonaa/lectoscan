//! The ScanSnap iX2500's JSON API over HTTPS: request bodies, the scan task, the profile archive
//! and the replies, without any I/O (`lectoscan-net` sends them).
//!
//! Every fact here comes from snapctl (MIT, <https://github.com/thecodinglab/snapctl>), whose
//! `docs/protocol.md` (read at commit `5153f31`) describes the iX2500 on firmware `0W00`; each
//! item names its section there ("section 9.2" means `docs/protocol.md` section 9.2). The scan
//! task and the profile archive are adapted from snapctl's `src/protocol/task.rs`,
//! `src/protocol/profile.rs` and `src/protocol/zip.rs`. Lectoscan has not been tried on a real
//! iX2500 yet.
//!
//! What is left out because snapctl marks it as unknown or because Lectoscan does not need it
//! yet: the page counters in the EEPROM (section 5.1), the profile chosen on the panel
//! (section 7.2, `profiles/scan-profile`; whether the scanner applies it is open, section 15),
//! long pages, manual and continuous feed, fixed paper sizes (their codes are open, section 15),
//! grey and black-and-white pages made on the scanner (their encoding is open, section 15: the
//! scanner is asked for colour and Lectoscan makes grey as it does for the iX1600), "continue
//! scanning" batches (section 9.3) and the UDP notifications (never received yet, section 15).

pub mod zip;

use serde_json::{Value, json};

use crate::scsi::{Sense, Side};
use crate::users::{PanelProfile, panel_prof_id, resolution_name};

/// The API's base path (section 4.1).
pub const BASE: &str = "/api/v2/";
/// The HTTPS port (section 1).
pub const PORT: u16 = 443;

/// `session/`: create and delete (section 6.3).
pub const SESSION: &str = "/api/v2/session/";
/// `session/auth-info/`: start and withdraw the approval on the panel (section 6.2).
pub const AUTH_POST: &str = "/api/v2/session/auth-info/";
/// `session/auth-info`: poll the approval (section 6.2).
pub const AUTH_GET: &str = "/api/v2/session/auth-info";
/// `device-info` (section 5.1).
pub const DEVICE_INFO: &str = "/api/v2/device-info";
/// `device-info/hardware-status` (section 5.2).
pub const HARDWARE_STATUS: &str = "/api/v2/device-info/hardware-status";
/// `init-function/connector-info` (section 6.4).
pub const CONNECTOR_GET: &str = "/api/v2/init-function/connector-info";
/// `init-function/connector-info/` `register` (section 6.4).
pub const CONNECTOR_POST: &str = "/api/v2/init-function/connector-info/";
/// `init-function/device/` `lock` and `keep_alive` (section 8.1).
pub const LOCK: &str = "/api/v2/init-function/device/";
/// `term-function/device/` `unlock` (section 8.1).
pub const UNLOCK: &str = "/api/v2/term-function/device/";
/// `scan-control/task/` `register` (section 10).
pub const TASK: &str = "/api/v2/scan-control/task/";
/// `scan-control/` `begin`, `cancel`, `notify`, `end` (section 9).
pub const CONTROL: &str = "/api/v2/scan-control/";
/// `scan-control/images/info` (section 11.1).
pub const IMAGES_INFO: &str = "/api/v2/scan-control/images/info";
/// `scan-control/images` (section 11.2).
pub const IMAGES: &str = "/api/v2/scan-control/images";
/// `scan-control/images/` `delete` (section 9.4).
pub const IMAGES_POST: &str = "/api/v2/scan-control/images/";
/// `profiles` (section 7.2).
pub const PROFILES_GET: &str = "/api/v2/profiles";
/// `profiles/` `apply` (section 7.3).
pub const PROFILES_POST: &str = "/api/v2/profiles/";

/// The device-info query Lectoscan sends without a session: names and firmware (section 5.1).
pub const DEVICE_INFO_QUERY: &str = "inquiry=parsed&firm_version=parsed&system=parsed";
/// The official client's query before the first batch of a job (section 5.1).
pub const DEVICE_INFO_BEFORE_SCAN: &str = "eep=parsed&inquiry=parsed&firm_version=parsed&sop=raw&sop_default=raw&imff=raw&system=parsed&state=raw&other_info=raw";

/// Lock functions (section 8.1).
pub const LOCK_SCAN: u8 = 1;
/// The settings lock: connector, profiles (section 8.1).
pub const LOCK_SETTINGS: u8 = 2;

/// `error_code` of a lock refused because another computer is selected on the panel, and of an
/// `apply` without a registration in the same session (sections 8.2, 7.5).
pub const NOT_PERMITTED: i64 = 0x0999;
/// `error_code` 1: "not ready, retry" (`images/info`, section 12.1), "owns no profiles" (`GET
/// profiles`, section 7.2), "busy" (`auth-info` `create`).
pub const CODE_ONE: i64 = 1;
/// `notify` `error_code` after a failed job (section 9.4).
pub const NOTIFY_FATAL: i64 = 65535;
/// Last image block deleted after a job (section 9.4).
pub const LAST_BLOCK: u32 = 2000;
/// Profiles a scanner holds in total (section 7.3).
pub const MAX_PROFILES: u64 = 100;
/// Characters of a profile name (section 7.4).
pub const MAX_NAME_CHARS: usize = 30;

/// Length of the hardware status block (section 5.2).
pub const STATUS_LEN: usize = 48;
/// Length of the iX2500's discovery reply (section 2.2).
pub const DISCOVERY_LEN: usize = 164;

/// Upper-case hex of `bytes`: how `local_id` goes on the wire (section 6.1).
pub fn upper_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02X}")).collect()
}

/// Lower-case hex.
pub fn lower_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Bytes of a hex string (either case); `None` for odd lengths or other characters.
pub fn from_hex(s: &str) -> Option<Vec<u8>> {
    let s = s.trim();
    if !s.len().is_multiple_of(2) || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok())
        .collect()
}

/// `{"local_id": "<LID>"}` (section 4.1).
pub fn connector_id(local_id: &str) -> Value {
    json!({ "local_id": local_id })
}

/// A write body: `{"mode": <mode>, "parameters": <parameters>}`; `parameters` left out when
/// `None` (section 4.1).
pub fn write_body(mode: &str, parameters: Option<Value>) -> Value {
    match parameters {
        Some(p) => json!({ "mode": mode, "parameters": p }),
        None => json!({ "mode": mode }),
    }
}

/// `auth-info` `create` (section 6.2, step 1).
pub fn auth_create(local_id: &str) -> Value {
    write_body(
        "create",
        Some(json!({ "connector_id": connector_id(local_id), "target": 1 })),
    )
}

/// `auth-info` `cancel` (section 6.2, step 4).
pub fn auth_cancel(local_id: &str, response: &str) -> Value {
    write_body(
        "cancel",
        Some(json!({ "connector_id": connector_id(local_id), "target": 1, "response": response })),
    )
}

/// The query of the approval poll (section 6.2, step 3).
pub fn auth_poll_query(local_id: &str, response: &str) -> String {
    format!("local_id={local_id}&target=1&response={response}")
}

/// State of the approval on the panel (section 6.2, step 3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Approval {
    /// 4097: the panel waits for the user.
    Waiting,
    /// 0: approved, with the key for every later session.
    Approved(String),
    /// 1: denied on the panel.
    Denied,
    /// 2: the prompt expired on the panel.
    Expired,
    /// Another status.
    Other(i64),
}

/// Parses `{"auth_info": {"status": n, "data": "..."}}`; `None` when it is not such a reply,
/// or approved without a key.
pub fn parse_approval(v: &Value) -> Option<Approval> {
    let info = v.get("auth_info")?;
    Some(match lenient_i64(info.get("status")?)? {
        0 => Approval::Approved(
            info.get("data")
                .and_then(Value::as_str)
                .filter(|k| !k.is_empty())?
                .to_owned(),
        ),
        1 => Approval::Denied,
        2 => Approval::Expired,
        4097 => Approval::Waiting,
        n => Approval::Other(n),
    })
}

/// The `challenge` of an `auth-info` `create` reply.
pub fn challenge(v: &Value) -> Option<&str> {
    v.get("challenge")
        .and_then(Value::as_str)
        .filter(|c| !c.trim().is_empty())
}

/// What goes into the SHA-256 of the approval response: the bytes of `local_id`, then the bytes
/// of the challenge, both hex strings decoded (section 6.2, step 2). `None` for a challenge
/// that is not hex.
pub fn response_input(local_id: &[u8; 16], challenge: &str) -> Option<Vec<u8>> {
    let mut input = local_id.to_vec();
    input.extend(from_hex(challenge).filter(|c| !c.is_empty())?);
    Some(input)
}

/// `session` `create` with the approved key (section 6.3).
pub fn session_create(local_id: &str, key: &str) -> Value {
    write_body(
        "create",
        Some(json!({
            "connector_id": connector_id(local_id),
            "timeout_minute": 1,
            "access_mode": 0,
            "scan_method": 1,
            "password": key,
        })),
    )
}

/// The `session_id` of a `session` `create` reply.
pub fn session_id(v: &Value) -> Option<&str> {
    v.get("session_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
}

/// This computer as the connector registration describes it (section 6.4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Host<'a> {
    /// The name the connector carries, e.g. `Lectoscan@PC`.
    pub connector_name: &'a str,
    /// The computer's name.
    pub device_name: &'a str,
    /// `aa:bb:cc:dd:ee:ff`.
    pub mac: &'a str,
    /// The IPv4 address the scanner reaches this computer at.
    pub ipv4: &'a str,
    /// The UDP port for the scanner's notifications (sent as a string, section 6.4).
    pub notification_port: u16,
}

/// `connector-info` `register` with `selected: 0` (section 6.4).
pub fn connector_register(local_id: &str, host: &Host<'_>) -> Value {
    write_body(
        "register",
        Some(json!({
            "selected": 0,
            "connector_info": {
                "version": 0,
                "connector_id": connector_id(local_id),
                "icon_info": {"local": {"color_code": "#0099CC", "icon_id": 13}},
                "interface": 2,
                "application_type": 2,
                "application_type_option": "ScanSnap",
                "function_type": 1,
                "function_detail": 0,
                "connector_name": host.connector_name,
                "device_name": host.device_name,
                "address_info": {
                    "mac_address": host.mac,
                    "ipv4_address": host.ipv4,
                    "ipv6_address": "",
                    "notification_port": host.notification_port.to_string(),
                },
            },
        })),
    )
}

/// Whether a `connector-info?detail=0` reply says the scanner knows this computer (section 6.4).
pub fn registered(v: &Value) -> bool {
    v.get("result_code").and_then(lenient_i64) == Some(1)
}

/// `lock` (section 8.1); `system_time` is the local time `YYYY-MM-DDTHH:MM:SS+HH:MM`.
pub fn lock(local_id: &str, function_type: u8, system_time: &str) -> Value {
    write_body(
        "lock",
        Some(json!({
            "system_time": system_time,
            "occupier_info": {
                "local_id": local_id,
                "function_type": function_type,
                "application_type": 2,
            },
        })),
    )
}

/// `unlock`, without `application_type` (section 8.1).
pub fn unlock(local_id: &str, function_type: u8) -> Value {
    write_body(
        "unlock",
        Some(json!({
            "occupier_info": { "local_id": local_id, "function_type": function_type },
        })),
    )
}

/// The device lock's `system_time` from local fields and the UTC offset in seconds (section
/// 8.1): no fractional seconds, `Z` for UTC.
pub fn system_time(fields: (i32, u8, u8, u8, u8, u8), offset_seconds: i32) -> String {
    let (y, mo, d, h, mi, s) = fields;
    let zone = if offset_seconds == 0 {
        "Z".to_owned()
    } else {
        let sign = if offset_seconds < 0 { '-' } else { '+' };
        let a = offset_seconds.unsigned_abs();
        format!("{sign}{:02}:{:02}", a / 3600, (a % 3600) / 60)
    };
    format!("{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{s:02}{zone}")
}

/// `scan-control/` `begin` without `other_info`: the job runs with the task's settings
/// (section 9.1, step 5).
pub fn begin(local_id: &str) -> Value {
    write_body(
        "begin",
        Some(json!({
            "connector_id": connector_id(local_id),
            "control_function": { "scan_mode": 3, "application_type": 1 },
        })),
    )
}

/// `scan-control/` `end` (section 9.4, step 2).
pub fn end(local_id: &str) -> Value {
    write_body(
        "end",
        Some(json!({ "connector_id": connector_id(local_id) })),
    )
}

/// `scan-control/` `notify` after a failed job (section 9.4).
pub fn notify(local_id: &str, error_code: i64, pages: u32) -> Value {
    write_body(
        "notify",
        Some(json!({
            "connector_id": connector_id(local_id),
            "notify_data": { "error_code": error_code, "scan_counter": pages },
        })),
    )
}

/// `scan-control/images/` `delete` of every block (section 9.4, step 1).
pub fn images_delete(local_id: &str) -> Value {
    write_body(
        "delete",
        Some(json!({
            "connector_id": connector_id(local_id),
            "image_block_num": 1,
            "last_image_block_num": LAST_BLOCK,
        })),
    )
}

/// `scan-control/task/` `register` (section 9.1, step 4).
pub fn task_register(local_id: &str, task: Value) -> Value {
    write_body(
        "register",
        Some(json!({ "connector_id": connector_id(local_id), "task": task })),
    )
}

/// The query of `images/info` for block `block` (section 9.2, step 1).
pub fn images_info_query(local_id: &str, duplex: bool, block: u32) -> String {
    let mode = if duplex { "duplex" } else { "simplex" };
    format!("local_id={local_id}&mode={mode}&image_block_num={block}")
}

/// The query of `images` for block `block` (section 9.2, step 2).
pub fn image_query(local_id: &str, block: u32) -> String {
    format!("local_id={local_id}&image_block_num={block}")
}

/// The query of `hardware-status` (section 5.2).
pub fn status_query(local_id: &str) -> String {
    format!("local_id={local_id}&operation_code=1")
}

/// What Lectoscan asks the scanner for in a scan task.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TaskSettings {
    /// Both sides.
    pub duplex: bool,
    /// 150, 200, 300 or 400 (section 10.5).
    pub dpi: u16,
    /// The scanner's double feed detection (mode page 0x38, SCANNER CONTROL 14).
    pub double_feed: bool,
}

/// `edge_image_process` `color_mode` colour (section 10.5): grey is made on the PC.
const COLOR: u8 = 2;
/// `compress` for the default compression level 3 (section 10.5).
const COMPRESS_DEFAULT: u8 = 4;
/// The capture resolution of the window descriptors (section 10.1).
const CAPTURE_DPI: u16 = 300;
/// Window width in 1/1200 inch (section 10.1).
const WINDOW_WIDTH: u32 = 10368;
/// Window length for documents up to 500 mm, which the iX2500 takes (section 10.1).
const WINDOW_LENGTH: u32 = 24240;
/// The tone curve of the SEND: `round(255 * (i/255)^(1/1.8))` (section 10.4), as a table so
/// the bytes never depend on floating point rounding (snapctl `task.rs` `GAMMA_CURVE`).
const GAMMA_CURVE: [u8; 256] = [
    0, 12, 17, 22, 25, 29, 32, 35, 37, 40, 42, 44, 47, 49, 51, 53, //
    55, 57, 58, 60, 62, 64, 65, 67, 69, 70, 72, 73, 75, 76, 78, 79, //
    80, 82, 83, 85, 86, 87, 89, 90, 91, 92, 94, 95, 96, 97, 98, 100, //
    101, 102, 103, 104, 105, 107, 108, 109, 110, 111, 112, 113, 114, 115, 116, 117, //
    118, 119, 120, 121, 122, 123, 124, 125, 126, 127, 128, 129, 130, 131, 132, 133, //
    134, 135, 136, 137, 138, 139, 139, 140, 141, 142, 143, 144, 145, 146, 146, 147, //
    148, 149, 150, 151, 152, 152, 153, 154, 155, 156, 157, 157, 158, 159, 160, 161, //
    161, 162, 163, 164, 165, 165, 166, 167, 168, 169, 169, 170, 171, 172, 172, 173, //
    174, 175, 175, 176, 177, 178, 178, 179, 180, 181, 181, 182, 183, 183, 184, 185, //
    186, 186, 187, 188, 188, 189, 190, 191, 191, 192, 193, 193, 194, 195, 195, 196, //
    197, 198, 198, 199, 200, 200, 201, 202, 202, 203, 204, 204, 205, 206, 206, 207, //
    208, 208, 209, 209, 210, 211, 211, 212, 213, 213, 214, 215, 215, 216, 217, 217, //
    218, 218, 219, 220, 220, 221, 222, 222, 223, 223, 224, 225, 225, 226, 226, 227, //
    228, 228, 229, 230, 230, 231, 231, 232, 233, 233, 234, 234, 235, 236, 236, 237, //
    237, 238, 238, 239, 240, 240, 241, 241, 242, 243, 243, 244, 244, 245, 245, 246, //
    247, 247, 248, 248, 249, 249, 250, 251, 251, 252, 252, 253, 253, 254, 254, 255, //
];

/// The 0x60-byte SET WINDOW descriptor of one side (section 10.1).
pub fn window_descriptor(side: Side) -> [u8; 0x60] {
    let mut d = [0u8; 0x60];
    let width = WINDOW_WIDTH.to_be_bytes();
    let len = WINDOW_LENGTH.to_be_bytes();
    d[0x00] = match side {
        Side::Front => 0x00,
        Side::Back => 0x80,
    };
    d[0x02..0x04].copy_from_slice(&CAPTURE_DPI.to_be_bytes());
    d[0x04..0x06].copy_from_slice(&CAPTURE_DPI.to_be_bytes());
    d[0x0E..0x12].copy_from_slice(&width);
    d[0x12..0x16].copy_from_slice(&len);
    d[0x19] = 5; // colour
    d[0x1A] = 8; // bits per pixel
    d[0x20] = 0x82; // JPEG
    d[0x21] = 4;
    d[0x40] = 0xC1;
    d[0x41] = 0x80;
    d[0x42] = 0x01;
    d[0x43] = 0x05;
    d[0x4D] = 0xC0;
    d[0x4E..0x52].copy_from_slice(&width);
    d[0x52..0x56].copy_from_slice(&len);
    d
}

/// One MODE SELECT parameter list: 4 zero header bytes, page code, length, data (section 10.2).
fn mode_page(code: u8, data: &[u8]) -> Value {
    let mut bytes = vec![0, 0, 0, 0, code, data.len() as u8];
    bytes.extend_from_slice(data);
    json!({ "parameter_list_length": bytes.len(), "mode_page": bytes })
}

/// The `task` of the first (and only) batch of a job: automatic size, normal feed, no long page,
/// no blank page removal on the scanner, compression 3, colour (sections 10.1 to 10.5).
pub fn task(s: &TaskSettings) -> Value {
    let sides: &[Side] = if s.duplex {
        &[Side::Front, Side::Back]
    } else {
        &[Side::Front]
    };
    let windows: Vec<Value> = sides
        .iter()
        .map(|&side| json!({ "window_descriptor_block": window_descriptor(side).to_vec() }))
        .collect();
    let mut page_2b = [0u8; 16];
    page_2b[..3].copy_from_slice(&[0x80, 0xC0, 0x80]);
    let mode_select = vec![
        mode_page(0x3C, &[0x87, 0x80, 0x80, 0xC0, 0, 0]),
        mode_page(
            0x38,
            &[if s.double_feed { 0xD0 } else { 0x00 }, 0, 0, 0x08, 0, 0],
        ),
        mode_page(0x35, &[0x00, 0x81, 0, 0, 0, 0]),
        mode_page(0x3A, &[0xC0, 0, 0, 0, 0x80, 0]),
        mode_page(0x2B, &page_2b),
        mode_page(0x32, &[0; 6]),
        mode_page(0x2F, &[1, 0, 0, 0, 0, 0]),
    ];
    let mut scanner_control = vec![json!({ "function_type": 1 })];
    if s.double_feed {
        scanner_control.push(json!({ "function_type": 14, "parameter1": 1 }));
    }
    let mut send = vec![0x00, 0x00, 0x10, 0x00, 0x01, 0x00, 0x01, 0x00, 0x00, 0x00];
    send.extend_from_slice(&GAMMA_CURVE);
    let doc = json!({
        "color_mode": COLOR,
        "color_adjustment": {"color": 1, "gray": 1, "monochrome": 1},
        "paper_handling": u8::from(s.duplex),
        "resolution": s.dpi,
        "rotate": 0,
        "blank_page": 0,
        "reduce_bleed_through": 0,
        "binary_density": 0,
        "compress": COMPRESS_DEFAULT,
    });
    json!({
        "streams": {
            "set_window": {
                "transfer_length": 8 + 0x60 * sides.len(),
                "window_descriptor_block_length": 0x60,
                "data": windows,
            },
            "mode_select": mode_select,
            "scanner_control": scanner_control,
            "send": [{ "transfer_data_type": 131, "transfer_length": send.len(), "data": send }],
        },
        "edge_image_process": {
            "document_type": 0,
            "common_parameter": {
                "feed": 0,
                "long_page": 0,
                "paper_size": 0,
                "crop_mode": 1,
                "carrier_sheet": 0,
                "carrier_sheet_unite_size": 0,
                "carrier_sheet_crop_size": 0,
                "reduce_vertical_line": 0,
                "tab_index": 0,
                "multi_feed": 1,
            },
            "individual_parameters": {
                "document": doc.clone(),
                "card": doc.clone(),
                "receipt": doc.clone(),
                "photo": doc,
            },
        },
    })
}

/// A number, also when it arrives as a string (section 11.1: "numbers may arrive as strings").
pub fn lenient_i64(v: &Value) -> Option<i64> {
    match v {
        Value::Number(n) => n.as_i64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

/// An RFC 7807 error reply (section 4.2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    /// The HTTP status.
    pub status: u16,
    /// The snake_case reason, e.g. `internal_error`.
    pub title: String,
    /// What qualifies it; its meaning depends on the endpoint (section 12.1).
    pub error_code: Option<i64>,
    /// The `extension` object of `GET profiles` (section 7.2).
    pub extension: Option<Value>,
}

impl Problem {
    /// The error reply in `body` for HTTP `status` (any status that is not 200).
    pub fn parse(status: u16, body: &[u8]) -> Problem {
        let v: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
        Problem {
            status,
            title: v
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            error_code: v.get("error_code").and_then(lenient_i64),
            extension: v.get("extension").cloned(),
        }
    }

    /// Plain English for the log and the command-line tool.
    pub fn describe(&self) -> String {
        let title = if self.title.is_empty() {
            "error"
        } else {
            &self.title
        };
        match self.error_code {
            Some(c) => format!("HTTP {} {title}, error code {c} (0x{c:04x})", self.status),
            None => format!("HTTP {} {title}", self.status),
        }
    }
}

/// The 48 bytes of a `hardware-status` reply (section 5.2); `None` when it has another shape.
pub fn hardware_status(v: &Value) -> Option<Vec<u8>> {
    let list = v.get("hardware_status")?.get("data_type00")?.as_array()?;
    let bytes: Option<Vec<u8>> = list
        .iter()
        .map(|x| lenient_i64(x).and_then(|n| u8::try_from(n).ok()))
        .collect();
    bytes.filter(|b| b.len() >= STATUS_LEN)
}

/// The `local_id` of the computer selected on the panel, bytes 24..40 of the hardware status
/// (section 5.2); `None` when none is selected or the block is short.
pub fn panel_host(status: &[u8]) -> Option<[u8; 16]> {
    let id: [u8; 16] = status.get(24..40)?.try_into().ok()?;
    (id != [0; 16]).then_some(id)
}

/// Whether a computer holds the device lock: byte 19 bit 0x80 (section 5.2).
pub fn locked(status: &[u8]) -> bool {
    status.get(19).is_some_and(|b| b & 0x80 != 0)
}

/// Whether the Scan button is pressed in a hardware status: byte 4 bit 0x01, or 0x20 for a long
/// press (sections 5.2 and 13.2).
pub fn button_bits(status: &[u8]) -> bool {
    status.get(4).is_some_and(|b| b & 0x21 != 0)
}

/// What `detected` says (section 12.2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Detected {
    /// `success`, empty or absent.
    Success,
    /// A SCSI sense as hex: key, ASC, ASCQ, maybe more.
    Sense(Sense),
    /// Neither: kept as it came.
    Other(String),
}

/// Parses a sense string such as `038003` or `0380010000003f` (section 12.2).
pub fn parse_sense(s: &str) -> Option<Sense> {
    let b = from_hex(s.get(..6)?)?;
    Some(Sense {
        key: b[0],
        asc: b[1],
        ascq: b[2],
        eom: false,
        info: 0,
    })
}

/// Reads a `detected` value (section 9.1 step 5, section 11.1).
pub fn detected(v: Option<&Value>) -> Detected {
    match v {
        None | Some(Value::Null) => Detected::Success,
        Some(Value::String(s)) => {
            let t = s.trim();
            if t.is_empty() || t.eq_ignore_ascii_case("success") {
                Detected::Success
            } else {
                parse_sense(t).map_or_else(|| Detected::Other(t.to_owned()), Detected::Sense)
            }
        }
        Some(other) => Detected::Other(other.to_string()),
    }
}

/// One entry of an `images/info` reply (section 11.1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SideInfo {
    /// `address.source`; `None` for an entry without an image.
    pub side: Option<Side>,
    /// `other_info.end_of_scan` `"true"` (any case, or a JSON true).
    pub end_of_scan: bool,
    /// `other_info.detected`.
    pub detected: Detected,
    /// `edge_image_process.blank_page_detection` 1: a blank side, not fetched.
    pub blank: bool,
    /// `other_info.data_size`, when present.
    pub data_size: Option<i64>,
}

/// The entries of an `images/info` reply, in order; `None` when there is no `metadata` array.
pub fn parse_images_info(v: &Value) -> Option<Vec<SideInfo>> {
    let list = v.get("metadata")?.as_array()?;
    Some(
        list.iter()
            .map(|m| {
                let other = |k: &str| m.get("other_info").and_then(|o| o.get(k));
                let side = match m
                    .get("address")
                    .and_then(|a| a.get("source"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                {
                    Some(s) if s.eq_ignore_ascii_case("front") => Some(Side::Front),
                    Some(s) if s.eq_ignore_ascii_case("back") => Some(Side::Back),
                    _ => None,
                };
                let end_of_scan = match other("end_of_scan") {
                    Some(Value::Bool(b)) => *b,
                    Some(Value::String(s)) => s.trim().eq_ignore_ascii_case("true"),
                    _ => false,
                };
                let blank = m
                    .get("edge_image_process")
                    .and_then(|e| e.get("blank_page_detection"))
                    .and_then(lenient_i64)
                    == Some(1);
                SideInfo {
                    side,
                    end_of_scan,
                    detected: detected(other("detected")),
                    blank,
                    data_size: other("data_size").and_then(lenient_i64),
                }
            })
            .collect(),
    )
}

/// What the scanner names itself in a `device-info` reply (section 5.1).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeviceNames {
    /// `parsed.inquiry` vendor, e.g. `RICOH`.
    pub vendor: String,
    /// `parsed.inquiry` product, e.g. `ScanSnap iX2500`.
    pub product: String,
    /// The firmware: `parsed.firm_version.main_version`, else the INQUIRY revision.
    pub firmware: String,
    /// `parsed.system.scanner_name`, `iX2500-<serial>`.
    pub scanner_name: String,
}

impl DeviceNames {
    /// The serial number: what follows the first `-` of the scanner name.
    pub fn serial(&self) -> Option<&str> {
        self.scanner_name
            .split_once('-')
            .map(|(_, s)| s.trim())
            .filter(|s| !s.is_empty())
    }
}

/// Reads the names of a `device-info` reply; missing fields stay empty. Field names inside
/// `parsed.inquiry` are not described in detail, so the usual spellings are tried, then the shape
/// of the text (an iX2500 on `0Y00` did not use the expected ones).
pub fn device_names(v: &Value) -> DeviceNames {
    let parsed = v.get("parsed").unwrap_or(&Value::Null);
    let text = |o: &Value, keys: &[&str]| {
        keys.iter()
            .find_map(|k| o.get(*k).and_then(Value::as_str))
            .map(|s| printable(s.trim()))
            .unwrap_or_default()
    };
    let inquiry = parsed.get("inquiry").unwrap_or(&Value::Null);
    let firm = parsed.get("firm_version").unwrap_or(&Value::Null);
    let system = parsed.get("system").unwrap_or(&Value::Null);
    let revision = text(inquiry, &["revision", "product_revision", "revision_level"]);
    let firmware = [text(firm, &["main_version"]), revision]
        .into_iter()
        .find(|s| !s.is_empty())
        .or_else(|| text_like(firm, &is_firmware))
        .or_else(|| text_like(inquiry, &is_firmware))
        .unwrap_or_default();
    let mut product = text(
        inquiry,
        &["product", "product_identification", "product_id"],
    );
    if product.is_empty() {
        product = text_like(inquiry, &|s| s.starts_with("ScanSnap ")).unwrap_or_default();
    }
    DeviceNames {
        vendor: text(inquiry, &["vendor", "vendor_identification", "vendor_id"]),
        product,
        firmware,
        scanner_name: text(system, &["scanner_name"]),
    }
}

/// The first text anywhere in `v` that `fits`.
fn text_like(v: &Value, fits: &dyn Fn(&str) -> bool) -> Option<String> {
    match v {
        Value::String(s) if fits(s.trim()) => Some(printable(s.trim())),
        Value::Array(a) => a.iter().find_map(|v| text_like(v, fits)),
        Value::Object(o) => o.values().find_map(|v| text_like(v, fits)),
        _ => None,
    }
}

/// A firmware version as ScanSnaps write it: `0W00`, `0Y00`.
fn is_firmware(s: &str) -> bool {
    matches!(s.as_bytes(), [a, b, c, d]
        if a.is_ascii_digit() && b.is_ascii_uppercase() && c.is_ascii_digit() && d.is_ascii_digit())
}

/// The field names of a reply, sorted, without their values: they tell what to read when a name
/// was not where it is expected.
pub fn field_names(v: &Value) -> String {
    fn walk(v: &Value, at: &str, out: &mut Vec<String>) {
        let Value::Object(o) = v else {
            out.push(at.to_owned());
            return;
        };
        for (k, v) in o {
            let k = printable(k);
            walk(
                v,
                &if at.is_empty() {
                    k
                } else {
                    format!("{at}.{k}")
                },
                out,
            );
        }
    }
    let mut out = Vec::new();
    if v.is_object() {
        walk(v, "", &mut out);
    }
    out.sort();
    out.join(", ")
}

/// Printable ASCII only: names reach the window, the log and the terminal.
fn printable(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_ascii_graphic() || c == ' ' {
                c
            } else {
                '?'
            }
        })
        .collect()
}

/// The one profile that lists this computer on the panel, in the official client's key order
/// (sections 7.1, 7.4). `prof_id` is 32 lower-case hex digits, `name` 1 to 30 characters.
pub fn own_profile(local_id: &str, prof_id: &str, name: &str) -> Value {
    let scan_info = json!({
        "color_mode": "color",
        "binary_density": 0,
        "color_mode_select": ["auto", "color", "gray", "monochrome"],
        "paper_handling": "both",
        "paper_handling_select": ["both", "single"],
        "resolution": "superfine",
        "resolution_select": ["auto", "normal", "fine", "superfine", "excellent"],
        "file_format": "pdf",
        "file_format_select": ["classified", "pdf", "jpeg"],
        "long_page": false,
        "long_page_select": [true, false],
        "long_page_enable": true,
        "feed": "normal",
        "feed_select": ["normal", "continuous", "manual"],
        "rotate": 0,
        "blank_page": true,
        "compress": 3,
        "paper_size": 0,
        "scan_mode": 1,
        "reduce_bleed_through": 2,
        "carrier_sheet": 0,
        "carrier_sheet_unite_size": 0,
        "carrier_sheet_crop_size": 0,
        "reduce_vertical_line": 1,
        "file_name_rule": {"kind": 1, "date_format": 1},
        "paper_protection": false,
    });
    json!({
        "user_id": local_id,
        "prof_id": prof_id,
        "prof_name": name,
        "prof_desc": format!("Scan to {name}"),
        "destination": name,
        "destination_icon_id": 0,
        "prof_revision": 1,
        "color_code": "#0099CC",
        "icon_id": 0,
        "classification_type": 0,
        "use_default": false,
        "prof_type": 0,
        "scan_limit": 0,
        "temporary_scan_info": scan_info,
    })
}

/// `profile.json` with only [`own_profile`], compact JSON (section 7.4).
pub fn profile_json(local_id: &str, prof_id: &str, name: &str) -> String {
    profiles_json(&[own_profile(local_id, prof_id, name)])
}

/// `profile.json` with `profiles`, in this order, compact JSON (section 7.4).
pub fn profiles_json(profiles: &[Value]) -> String {
    json!({ "version": 10, "profiles": profiles }).to_string()
}

/// A profile with which the scanner saves to a shared folder by itself (`prof_type` 3), owned by
/// `local_id` and listed under this computer's entry on the panel; `None` when `p` has no folder.
///
/// This is not from snapctl, which writes no such profiles. It is the shape ScanSnap Home gives
/// them on an iX2500, as an owner's own tool writes them and scans to a NAS with
/// them every day. It differs from the iX1600's ([`crate::network_folder`]): the settings are one
/// `temporary_scan_info` object, the file format is a name, the account flag is `isAuthUser`.
/// What the owner found besides: the scanner names the files `DDMMYYYYhhmmss.pdf` whatever the
/// file name rule says, it cannot save to a share without an account (a 0-byte file and an
/// authentication error on the panel), and folders are not offered 600 dpi (300 is written
/// instead). `turn` is not used: the code the iX2500 takes for it is not known.
pub fn folder_profile(local_id: &str, host_id: &str, p: &PanelProfile) -> Option<Value> {
    let f = p.folder.as_ref()?;
    let resolution = match p.dpi {
        600 => "superfine",
        dpi => resolution_name(dpi).unwrap_or("superfine"),
    };
    let scan_info = json!({
        "searchable_pdf_setting": {"enable": false},
        "paper_size": 0,
        "long_page_select": [false, true],
        "manual_combine": false,
        "carrier_sheet_unite_size": 0,
        "feed": "normal",
        "reduce_vertical_line": 1,
        "paper_handling": if p.duplex { "both" } else { "single" },
        "compress": 3,
        "carrier_sheet_crop_size": 0,
        "resolution": resolution,
        "blank_page": f.drop_blank,
        "scan_mode": 1,
        "long_page_enable": true,
        "rotate": 1,
        "file_name_rule": {"kind": 1, "prefix": "Scan", "date_format": 16},
        "pdf_file_split": "0",
        "reduce_bleed_through": 2,
        "file_format_select": ["jpeg", "pdf"],
        "color_mode_select": ["auto", "color", "gray", "monochrome"],
        "carrier_sheet": 1,
        "long_page": false,
        "file_format": "pdf",
        "pdf_file_split_select": ["0"],
        "paper_handling_select": ["both", "single"],
        "manual_combine_select": [false],
        "feed_select": ["normal", "continuous", "manual"],
        "paper_protection": true,
        "resolution_select": ["auto", "normal", "fine", "superfine"],
        "color_mode": if p.color { "color" } else { "gray" },
    });
    let prof_id = match from_hex(&p.prof_id).filter(|b| b.len() == 16) {
        Some(b) => lower_hex(&b),
        None => panel_prof_id(&p.prof_id, "ix2500"),
    };
    Some(json!({
        "use_default": true,
        "scan_limit": 0,
        "prof_type": crate::network_folder::PROF_TYPE,
        "temporary_scan_info": scan_info,
        "prof_desc": "",
        "user_id": local_id,
        "icon_id": 92,
        "color_code": "#0099CC",
        "classification_type": 1,
        "network_folder_info": f.info_ix2500(host_id),
        "prof_revision": 1,
        "destination": PANEL_DESTINATION,
        "prof_id": prof_id,
        "prof_name": p.name,
    }))
}

/// The `destination` of folder profiles: the name this computer's own profile is listed under
/// (section 7.1), so the folders stand with it on the panel.
const PANEL_DESTINATION: &str = "Lectoscan";

/// The ZIP of `POST profiles/` with one profile: `profile.json`, then `info.json` (section 7.3).
pub fn profile_archive(
    local_id: &str,
    prof_id: &str,
    name: &str,
    when: zip::DosTime,
) -> Option<Vec<u8>> {
    profile_set_archive(&[own_profile(local_id, prof_id, name)], when)
}

/// The ZIP of `POST profiles/` with `profiles`: `profile.json`, then `info.json` with their
/// number (section 7.3). `apply` replaces every profile of the uploading `local_id` with these.
pub fn profile_set_archive(profiles: &[Value], when: zip::DosTime) -> Option<Vec<u8>> {
    zip::write(
        &[
            zip::Entry {
                name: "profile.json".into(),
                data: profiles_json(profiles).into_bytes(),
            },
            zip::Entry {
                name: "info.json".into(),
                data: json!({ "total_number": profiles.len() })
                    .to_string()
                    .into_bytes(),
            },
        ],
        when,
    )
}

/// The profiles of a `GET profiles` reply (the ZIP of an ID that owns some): the entries of its
/// `profile.json`, which the scanner returns as they were uploaded (section 7.4).
pub fn owned_profile_list(zip_bytes: &[u8]) -> Option<Vec<Value>> {
    let files = zip::read(zip_bytes).ok()?;
    let f = files.iter().find(|f| f.name == "profile.json")?;
    let v: Value = serde_json::from_slice(&f.data).ok()?;
    Some(v["profiles"].as_array().cloned().unwrap_or_default())
}

/// How many profiles a `GET profiles` reply holds (see [`owned_profile_list`]).
pub fn owned_profiles(zip_bytes: &[u8]) -> Option<u64> {
    owned_profile_list(zip_bytes).map(|l| l.len() as u64)
}

/// The `Content-Type` of the profile upload (section 7.3).
pub const MULTIPART_TYPE: &str = "multipart/form-data; boundary=boundary";
const MULTIPART_TAIL: &[u8] = b"\r\n--boundary--\n";
const ZIP_MARKER: &[u8] = b"Content-Type:application/octet-stream\n\n";

/// The multipart body of `POST profiles/`, byte for byte as section 7.3 gives it.
pub fn multipart(local_id: &str, zip: &[u8]) -> Vec<u8> {
    let json = write_body(
        "apply",
        Some(json!({ "connector_id": connector_id(local_id) })),
    );
    let mut out = format!(
        "\n\n--boundary\nContent-Disposition: form-data; name=\"json_data\"\n\
         Content-Type: application/json; charset=UTF-8\n\n{json} \n\
         --boundary\nContent-Disposition: form-data; name=\"binary_data\";\
         filename=\"zipfile.zip\"\n"
    )
    .into_bytes();
    out.extend_from_slice(ZIP_MARKER);
    out.extend_from_slice(zip);
    out.extend_from_slice(MULTIPART_TAIL);
    out
}

/// The JSON part and the ZIP of a profile upload (for the test scanner).
pub fn split_multipart(body: &[u8]) -> Option<(Value, &[u8])> {
    let json_at = find(body, b"charset=UTF-8\n\n")? + b"charset=UTF-8\n\n".len();
    let json_end = json_at + find(&body[json_at..], b" \n--boundary")?;
    let json = serde_json::from_slice(&body[json_at..json_end]).ok()?;
    let zip_at = find(body, ZIP_MARKER)? + ZIP_MARKER.len();
    Some((json, body[zip_at..].strip_suffix(MULTIPART_TAIL)?))
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// The scanner-wide profile count of a `GET profiles` error reply of an ID that owns none:
/// `extension.total_number` (section 7.2).
pub fn total_profiles(p: &Problem) -> Option<u64> {
    p.extension
        .as_ref()?
        .get("total_number")
        .and_then(lenient_i64)
        .and_then(|n| u64::try_from(n).ok())
}

/// A notification datagram (section 13.1); never received from a real iX2500 yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Notice {
    /// 1 scan, 2 end scan, 3 cancel, 16..18 release, 32 scan timeout, 33 available, 35 a
    /// computer was selected, 48 profiles changed.
    pub command: u32,
    /// The `local_id` it is for; all zero for every computer.
    pub target: [u8; 16],
}

/// Parses a 68-byte notification: length 68 at 0, `ssNR` at 4 (section 13.1).
pub fn parse_notice(b: &[u8]) -> Option<Notice> {
    if b.len() < 68 || b[0..4] != 68u32.to_be_bytes() || b[4..8] != *b"ssNR" {
        return None;
    }
    Some(Notice {
        command: u32::from_be_bytes(b[8..12].try_into().ok()?),
        target: b[52..68].try_into().ok()?,
    })
}

/// Builds a notification (for the test scanner).
pub fn notice(command: u32, target: [u8; 16]) -> [u8; 68] {
    let mut b = [0u8; 68];
    b[0..4].copy_from_slice(&68u32.to_be_bytes());
    b[4..8].copy_from_slice(b"ssNR");
    b[8..12].copy_from_slice(&command.to_be_bytes());
    b[52..68].copy_from_slice(&target);
    b
}

/// A made-up 164-byte iX2500 discovery reply (section 2.2), for the test scanner: scanner IP
/// empty, the closed legacy ports, RED mode, `occupied` when a computer is selected.
pub fn discovery_reply(serial: &str, mac: [u8; 6], selected: Option<[u8; 16]>) -> Vec<u8> {
    let mut r = vec![0u8; DISCOVERY_LEN];
    r[0..4].copy_from_slice(b"ssNR");
    r[20..24].copy_from_slice(&53218u32.to_be_bytes());
    r[24..28].copy_from_slice(&53219u32.to_be_bytes());
    r[28..34].copy_from_slice(&mac);
    r[36..40].copy_from_slice(&0x3800_0000u32.to_be_bytes());
    let name = format!("iX2500-{serial}");
    let n = name.len().min(64);
    r[40..40 + n].copy_from_slice(&name.as_bytes()[..n]);
    r[104..120].copy_from_slice(b"ScanSnap iX2500 ");
    let s = serial.len().min(12);
    r[132..132 + s].copy_from_slice(&serial.as_bytes()[..s]);
    if let Some(id) = selected {
        r[144..146].copy_from_slice(&1u16.to_be_bytes());
        r[148..164].copy_from_slice(&id);
    }
    r[147] = 0x50;
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::network_folder::NetworkFolder;

    const LID: &str = "E4B392AB509C48098959C1D9B3AC0187";

    #[test]
    fn hex_both_ways() {
        assert_eq!(upper_hex(&[0xab, 0x01]), "AB01");
        assert_eq!(lower_hex(&[0xab, 0x01]), "ab01");
        assert_eq!(from_hex("aB01"), Some(vec![0xab, 0x01]));
        assert_eq!(from_hex("abc"), None);
        assert_eq!(from_hex("xy"), None);
    }

    #[test]
    fn approval_input_and_replies() {
        // snapctl src/api/auth.rs test vector: SHA-256 of 0x11 x 16 then 00..0f
        let input = response_input(&[0x11; 16], "000102030405060708090a0b0c0d0e0f").unwrap();
        assert_eq!(input.len(), 32);
        assert_eq!(&input[16..], &(0u8..16).collect::<Vec<_>>()[..]);
        assert_eq!(response_input(&[0; 16], "xyz"), None);
        assert_eq!(response_input(&[0; 16], ""), None);
        let p = |s: &str| parse_approval(&serde_json::from_str(s).unwrap());
        assert_eq!(
            p(r#"{"auth_info":{"status":4097,"data":""}}"#),
            Some(Approval::Waiting)
        );
        assert_eq!(
            p(r#"{"auth_info":{"status":"0","data":"KEY"}}"#),
            Some(Approval::Approved("KEY".into()))
        );
        assert_eq!(p(r#"{"auth_info":{"status":0,"data":""}}"#), None);
        assert_eq!(p(r#"{"auth_info":{"status":1}}"#), Some(Approval::Denied));
        assert_eq!(p(r#"{"auth_info":{"status":2}}"#), Some(Approval::Expired));
        assert_eq!(p(r#"{"auth_info":{"status":7}}"#), Some(Approval::Other(7)));
        assert_eq!(p(r#"{}"#), None);
    }

    #[test]
    fn bodies_as_the_protocol_gives_them() {
        // snapctl tests/golden/requests/begin.http and auth_create.http
        assert_eq!(
            begin(LID).to_string(),
            r#"{"mode":"begin","parameters":{"connector_id":{"local_id":"E4B392AB509C48098959C1D9B3AC0187"},"control_function":{"scan_mode":3,"application_type":1}}}"#
        );
        assert_eq!(
            auth_create(LID).to_string(),
            r#"{"mode":"create","parameters":{"connector_id":{"local_id":"E4B392AB509C48098959C1D9B3AC0187"},"target":1}}"#
        );
        assert_eq!(
            write_body("delete", None).to_string(),
            r#"{"mode":"delete"}"#
        );
        let s = session_create(LID, "K");
        assert_eq!(s["parameters"]["timeout_minute"], 1);
        assert_eq!(s["parameters"]["password"], "K");
        let u = unlock(LID, LOCK_SCAN);
        assert!(
            u["parameters"]["occupier_info"]
                .get("application_type")
                .is_none()
        );
        let l = lock(LID, LOCK_SETTINGS, "2026-12-14T12:00:00+01:00");
        assert_eq!(l["parameters"]["occupier_info"]["application_type"], 2);
        assert_eq!(l["parameters"]["occupier_info"]["function_type"], 2);
        let host = Host {
            connector_name: "Lectoscan@PC",
            device_name: "PC",
            mac: "02:00:00:00:00:01",
            ipv4: "192.0.2.10",
            notification_port: 55265,
        };
        let r = connector_register(LID, &host);
        assert_eq!(r["parameters"]["selected"], 0);
        assert_eq!(
            r["parameters"]["connector_info"]["address_info"]["notification_port"], "55265",
            "a string"
        );
        assert_eq!(
            images_info_query(LID, true, 3),
            format!("local_id={LID}&mode=duplex&image_block_num=3")
        );
    }

    #[test]
    fn system_time_with_offsets() {
        assert_eq!(
            system_time((2026, 12, 14, 12, 0, 0), 3600),
            "2026-12-14T12:00:00+01:00"
        );
        assert_eq!(
            system_time((2026, 1, 2, 3, 4, 5), 0),
            "2026-01-02T03:04:05Z"
        );
        assert_eq!(
            system_time((2026, 1, 2, 3, 4, 5), -(5 * 3600 + 30 * 60)),
            "2026-01-02T03:04:05-05:30"
        );
    }

    #[test]
    fn the_task_matches_snapctls_fixture_apart_from_the_chosen_values() {
        // snapctl tests/fixtures/task/default_color_300dpi_simplex.json: the streams are the
        // same; edge_image_process differs only where Lectoscan chooses (colour, no blank page
        // removal on the scanner)
        let t = task(&TaskSettings {
            duplex: false,
            dpi: 300,
            double_feed: true,
        });
        let streams = &t["streams"];
        assert_eq!(streams["set_window"]["transfer_length"], 104);
        let w = streams["set_window"]["data"][0]["window_descriptor_block"]
            .as_array()
            .unwrap();
        let w: Vec<u64> = w.iter().map(|x| x.as_u64().unwrap()).collect();
        assert_eq!(w.len(), 96);
        assert_eq!(&w[0..6], &[0, 0, 1, 44, 1, 44]);
        assert_eq!(&w[14..22], &[0, 0, 40, 128, 0, 0, 94, 176]);
        assert_eq!((w[0x19], w[0x1A], w[0x20], w[0x21]), (5, 8, 130, 4));
        assert_eq!(&w[0x40..0x44], &[193, 128, 1, 5]);
        let pages: Vec<u64> = streams["mode_select"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["mode_page"][4].as_u64().unwrap())
            .collect();
        assert_eq!(pages, [0x3C, 0x38, 0x35, 0x3A, 0x2B, 0x32, 0x2F]);
        assert_eq!(streams["mode_select"][1]["mode_page"][6], 0xD0);
        assert_eq!(streams["mode_select"][4]["parameter_list_length"], 22);
        assert_eq!(
            streams["scanner_control"],
            json!([{"function_type": 1}, {"function_type": 14, "parameter1": 1}])
        );
        let send = streams["send"][0]["data"].as_array().unwrap();
        assert_eq!(send.len(), 266);
        assert_eq!(streams["send"][0]["transfer_length"], 266);
        let doc = &t["edge_image_process"]["individual_parameters"]["document"];
        assert_eq!(
            (
                &doc["color_mode"],
                &doc["resolution"],
                &doc["paper_handling"]
            ),
            (&json!(2), &json!(300), &json!(0))
        );
        assert_eq!(t["edge_image_process"]["common_parameter"]["crop_mode"], 1);
    }

    #[test]
    fn the_gamma_table_is_the_curve() {
        for (i, &v) in GAMMA_CURVE.iter().enumerate() {
            let want = (255.0 * (i as f64 / 255.0).powf(1.0 / 1.8)).round() as u8;
            assert_eq!(v, want, "entry {i}");
        }
    }

    #[test]
    fn duplex_and_without_double_feed_detection() {
        let t = task(&TaskSettings {
            duplex: true,
            dpi: 150,
            double_feed: false,
        });
        assert_eq!(t["streams"]["set_window"]["transfer_length"], 8 + 2 * 96);
        assert_eq!(
            t["streams"]["set_window"]["data"][1]["window_descriptor_block"][0],
            0x80
        );
        assert_eq!(t["streams"]["mode_select"][1]["mode_page"][6], 0);
        assert_eq!(
            t["streams"]["scanner_control"],
            json!([{"function_type": 1}])
        );
        let doc = &t["edge_image_process"]["individual_parameters"]["photo"];
        assert_eq!(
            (&doc["paper_handling"], &doc["resolution"]),
            (&json!(1), &json!(150))
        );
    }

    #[test]
    fn images_info_entries() {
        // shapes of snapctl tests/fixtures/images_info/*.json
        let v: Value = serde_json::from_str(
            r#"{"metadata":[
              {"address":{"source":"front","uri":""},"other_info":{"data_size":"1048576","end_of_scan":"false","detected":"success"}},
              {"address":{"source":"back"},"other_info":{"end_of_scan":"TRUE","detected":""}},
              {"address":{"source":"front"},"other_info":{"data_size":0,"end_of_scan":true,"detected":"0380010000003f"}},
              {"address":{},"edge_image_process":{"blank_page_detection":"1"}}
            ]}"#,
        )
        .unwrap();
        let e = parse_images_info(&v).unwrap();
        assert_eq!(e.len(), 4);
        assert_eq!(e[0].side, Some(Side::Front));
        assert!(!e[0].end_of_scan);
        assert_eq!(e[0].detected, Detected::Success);
        assert_eq!(e[0].data_size, Some(1_048_576));
        assert_eq!((e[1].side, e[1].end_of_scan), (Some(Side::Back), true));
        match &e[2].detected {
            Detected::Sense(s) => assert!(s.is_paper_jam()),
            other => panic!("{other:?}"),
        }
        assert!(e[2].end_of_scan);
        assert_eq!(e[3].side, None);
        assert!(e[3].blank);
        assert_eq!(parse_images_info(&json!({})), None);
    }

    #[test]
    fn sense_strings() {
        assert!(parse_sense("038003").unwrap().is_feeder_empty());
        assert!(parse_sense("038007").unwrap().is_double_feed());
        assert!(parse_sense("0380010000003f").unwrap().is_paper_jam());
        assert_eq!(parse_sense("0380"), None);
        assert_eq!(detected(Some(&json!("SUCCESS"))), Detected::Success);
        assert_eq!(
            detected(Some(&json!("nonsense"))),
            Detected::Other("nonsense".into())
        );
    }

    #[test]
    fn hardware_status_fields() {
        let mut bytes = vec![0u8; 48];
        bytes[3] = 0x80;
        bytes[19] = 0x80;
        bytes[24..40].fill(0x42);
        let v = json!({"hardware_status": {"data_type00": bytes}});
        let hw = hardware_status(&v).unwrap();
        assert!(locked(&hw));
        assert_eq!(panel_host(&hw), Some([0x42; 16]));
        assert!(!button_bits(&hw));
        let mut pressed = hw.clone();
        pressed[4] = 0x20;
        assert!(button_bits(&pressed));
        assert_eq!(panel_host(&[0u8; 48]), None);
        assert_eq!(
            hardware_status(&json!({"hardware_status": {"data_type00": [1, 2]}})),
            None
        );
    }

    #[test]
    fn problems_and_the_profile_count() {
        let p = Problem::parse(
            500,
            br#"{"error_code":1,"extension":{"specific_number":0,"specific_version":10,"total_number":7},"instance":"/api/v2/profiles","mode":"","status":500,"title":"internal_error","type":"about:blank"}"#,
        );
        assert_eq!(p.error_code, Some(1));
        assert_eq!(total_profiles(&p), Some(7));
        assert_eq!(
            p.describe(),
            "HTTP 500 internal_error, error code 1 (0x0001)"
        );
        let q = Problem::parse(401, b"");
        assert_eq!(
            (q.error_code, q.describe()),
            (None, "HTTP 401 error".to_owned())
        );
    }

    #[test]
    fn device_names_and_serial() {
        let v = json!({"parsed": {
            "inquiry": {"vendor": "RICOH", "product": "ScanSnap iX2500", "revision": "0W00"},
            "firm_version": {"main_version": "0W00"},
            "system": {"scanner_name": "iX2500-TEST000002"}}});
        let n = device_names(&v);
        assert_eq!(
            (n.vendor.as_str(), n.product.as_str(), n.firmware.as_str()),
            ("RICOH", "ScanSnap iX2500", "0W00")
        );
        assert_eq!(n.serial(), Some("TEST000002"));
        assert_eq!(device_names(&json!({})).serial(), None);
    }

    #[test]
    fn names_under_other_fields_are_found_by_their_shape() {
        let v = json!({"parsed": {
            "inquiry": {"maker": "RICOH", "unit": {"name": "ScanSnap iX2500"}},
            "firm_version": {"main": "0Y00", "sub": "12"},
            "system": {"scanner_name": "iX2500-TEST000002"}}});
        let n = device_names(&v);
        assert_eq!(
            (n.product.as_str(), n.firmware.as_str()),
            ("ScanSnap iX2500", "0Y00")
        );
        // the version as plain text
        let n = device_names(&json!({"parsed": {"firm_version": "0Y00"}}));
        assert_eq!((n.product.as_str(), n.firmware.as_str()), ("", "0Y00"));
        // nothing that looks like one: no guess
        let n = device_names(&json!({"parsed": {"firm_version": {"sub": "12"}}}));
        assert_eq!(n.firmware, "");
    }

    #[test]
    fn the_fields_of_a_reply_are_listed_without_their_values() {
        let v = json!({"parsed": {"system": {"scanner_name": "iX2500-TEST000002"},
            "inquiry": {"maker": "RICOH", "ids": [1, 2]}}});
        assert_eq!(
            field_names(&v),
            "parsed.inquiry.ids, parsed.inquiry.maker, parsed.system.scanner_name"
        );
        assert_eq!(field_names(&json!({})), "");
    }

    #[test]
    fn the_profile_upload() {
        let json = profile_json(LID, "0123456789abcdef0123456789abcdef", "Lectoscan");
        let v: Value = serde_json::from_str(&json).unwrap();
        assert_eq!(v["version"], 10);
        assert_eq!(v["profiles"][0]["user_id"], LID);
        assert_eq!(v["profiles"][0]["destination"], "Lectoscan");
        assert!(json.starts_with(r#"{"version":10,"profiles":[{"user_id":"#));
        let zip = profile_archive(
            LID,
            "0123456789abcdef0123456789abcdef",
            "Lectoscan",
            zip::DosTime::new(2026, 12, 20, 0, 0, 0),
        )
        .unwrap();
        let body = multipart(LID, &zip);
        assert!(
            body.starts_with(
                b"\n\n--boundary\nContent-Disposition: form-data; name=\"json_data\"\n"
            )
        );
        assert!(body.ends_with(b"\r\n--boundary--\n"));
        let (j, z) = split_multipart(&body).unwrap();
        assert_eq!(j["mode"], "apply");
        assert_eq!(j["parameters"]["connector_id"]["local_id"], LID);
        let files = zip::read(z).unwrap();
        assert_eq!(files[0].name, "profile.json");
        assert_eq!(files[0].data, json.as_bytes());
        assert_eq!(files[1].data, br#"{"total_number":1}"#);
    }

    fn nas(dpi: u16, color: bool, duplex: bool) -> PanelProfile {
        PanelProfile {
            folder: Some(NetworkFolder {
                server: "192.0.2.10".into(),
                path: "/scans/post".into(),
                user: "scanner".into(),
                password: "secret".into(),
                drop_blank: true,
                turn: false,
            }),
            ..PanelProfile::new(
                "0123456789ABCDEF0123456789ABCDEF",
                "NAS",
                dpi,
                color,
                duplex,
            )
        }
    }

    #[test]
    fn a_network_folder_in_the_shape_the_ix2500_takes() {
        let v = folder_profile(LID, "1122334455667788", &nas(200, false, false)).unwrap();
        assert_eq!(v["prof_type"], 3);
        assert_eq!(v["user_id"], LID);
        assert_eq!(v["prof_id"], "0123456789abcdef0123456789abcdef");
        assert_eq!(v["prof_name"], "NAS");
        // grouped under this computer's entry on the panel
        assert_eq!(v["destination"], "Lectoscan");
        let s = &v["temporary_scan_info"];
        assert!(s.is_object(), "an object, not the iX1600's scan_info array");
        assert!(v.get("scan_info").is_none());
        assert_eq!(s["resolution"], "fine");
        assert_eq!(s["color_mode"], "gray");
        assert_eq!(s["paper_handling"], "single");
        assert_eq!(s["file_format"], "pdf");
        assert_eq!(s["blank_page"], true);
        let f = &v["network_folder_info"];
        assert_eq!(f["isAuthUser"], 1);
        assert!(f.get("isRequestAuth").is_none());
        assert_eq!(f["server_host"], "192.0.2.10");
        assert_eq!(f["ip_address"], "192.0.2.10");
        assert_eq!(f["folder_path"], "/scans/post");
        assert_eq!(f["host_id"], "1122334455667788");
        // sealed as for the iX1600 (see network_folder.rs)
        assert_eq!(f["user"], "IMzjtvi7Wq15ZHxj2Zz61w==");
        assert_ne!(f["password"], "secret");

        // 600 dpi is not offered for folders on the iX2500: 300 instead
        let v = folder_profile(LID, "1122334455667788", &nas(600, true, true)).unwrap();
        assert_eq!(v["temporary_scan_info"]["resolution"], "superfine");
        assert_eq!(v["temporary_scan_info"]["color_mode"], "color");
        assert_eq!(v["temporary_scan_info"]["paper_handling"], "both");
        // a name is no address: only the server field holds it
        let mut named = nas(300, true, true);
        named.folder.as_mut().unwrap().server = "nas".into();
        let v = folder_profile(LID, "1122334455667788", &named).unwrap();
        assert_eq!(v["network_folder_info"]["ip_address"], "");
        // a profile without a folder is none of these
        let plain = PanelProfile::new("0123456789abcdef0123456789abcdef", "PC", 300, true, true);
        assert!(folder_profile(LID, "1122334455667788", &plain).is_none());
    }

    #[test]
    fn a_profile_set_holds_this_computers_profile_and_the_folders() {
        let own = own_profile(LID, "99998888777766665555444433332222", "Lectoscan");
        let folder = folder_profile(LID, "1122334455667788", &nas(300, true, true)).unwrap();
        let zip = profile_set_archive(
            &[own.clone(), folder],
            zip::DosTime::new(2026, 12, 29, 0, 0, 0),
        )
        .unwrap();
        let files = zip::read(&zip).unwrap();
        assert_eq!(files[0].name, "profile.json");
        let v: Value = serde_json::from_slice(&files[0].data).unwrap();
        assert_eq!(v["version"], 10);
        assert_eq!(v["profiles"][0], own);
        assert_eq!(v["profiles"][1]["prof_type"], 3);
        assert_eq!(files[1].data, br#"{"total_number":2}"#);
        assert_eq!(owned_profiles(&zip), Some(2));
        assert_eq!(owned_profiles(b"no zip"), None);
        // the one-profile archive stays as it was
        let one = profile_archive(
            LID,
            "99998888777766665555444433332222",
            "Lectoscan",
            zip::DosTime::new(2026, 12, 29, 0, 0, 0),
        )
        .unwrap();
        assert_eq!(owned_profiles(&one), Some(1));
    }

    #[test]
    fn notices_round_trip() {
        let n = notice(1, [0; 16]);
        assert_eq!(
            parse_notice(&n),
            Some(Notice {
                command: 1,
                target: [0; 16]
            })
        );
        assert_eq!(parse_notice(&n[..67]), None);
    }
}
