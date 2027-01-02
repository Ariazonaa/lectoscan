//! What differs between the scanner models Lectoscan can drive.
//!
//! Every model of the `ssNR` dialect uses the same framing, ports, registration, user list and SCSI
//! tunnel; a [`Model`] holds only what differs on the wire. It is chosen from what the scanner
//! names itself: the product name of the discovery reply, the device name of the `0x13` reply or
//! the INQUIRY answer (see [`Model::by_name`]).
//!
//! iX1600: our own captures and live tests (`docs/protocol/ix1600-notes.md`). iX1500: the write-up
//! and code of scansnack (MIT, <https://github.com/elte0/scansnack>, `docs/protocol-ix1500.md`
//! and `src/scansnap/adapters/ix1500/`, read at commit `cf3464f`); every iX1500 value below names
//! its place there. The iX1500 has not been tried with Lectoscan on a real device yet.
//!
//! iX2500: it answers the same `ssNR` search, but speaks a JSON API over HTTPS instead of the SCSI
//! tunnel ([`Api::Https`], see [`crate::ix2500`]). Its facts come from snapctl (MIT,
//! <https://github.com/thecodinglab/snapctl>, `docs/protocol.md`, read at commit `5153f31`); every
//! iX2500 value below names its section there. The iX2500 has not been tried with Lectoscan on a
//! real device yet.
//!
//! iX1300: the newer `VENS` layout ([`Api::VensNew`], see [`crate::ix1300`]), from ix1300-wifi
//! (MIT, <https://github.com/zer0pwned/ix1300-wifi>, `PROTOCOL.md` at commit `22b4592`) and
//! scansnap-vens (Apache-2.0 OR MIT, <https://github.com/P4suta/scansnap-vens>, commit
//! `8c8c312`). It has not been tried with Lectoscan on a real device yet.
//!
//! iX500, iX100, iX110: the older `VENS` layout ([`Api::VensOld`], see [`crate::ix500`]), from
//! scansnack's iX500 write-up and its iX100 pull request #31, with AirScap and open-scansnap
//! (all MIT); every value below names its place. None of them has been tried with Lectoscan on
//! a real device yet.
//!
//! `V2ss` is not built here: [`Model::by_name`] knows no model of it, and it stays "not
//! supported yet".

use crate::probe::Dialect;

/// How the panel's Scan button reaches the host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonSignal {
    /// In the `C2` status (byte 14 bit 5 and the byte 4 pulse), polled by the host (iX1600).
    Status,
    /// As a 48-byte UDP datagram to the host port announced in the registration (iX1500; see
    /// [`crate::status::parse_button_notice`]).
    Udp,
}

/// How the PC talks to the scanner once it is found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Api {
    /// Control calls on TCP 53219 and the SCSI tunnel on TCP 53218 (iX1500, iX1600).
    Ssnr,
    /// A JSON API over HTTPS on TCP 443 with a pinned certificate and approval on the touch
    /// panel (iX2500; snapctl `docs/protocol.md` sections 1, 3 and 4).
    Https,
    /// The newer `VENS` layout of the iX1300: a reservation on TCP 53219 with the host ID the
    /// scanner has registered, SCSI commands in `VENS` frames on TCP 53218, the Scan button as a
    /// UDP datagram (ix1300-wifi `PROTOCOL.md` sections 5 to 8; see [`crate::ix1300`]).
    VensNew,
    /// The older `VENS` layout: control calls on TCP 53219 with a registration that carries the
    /// Wi-Fi password, the SCSI tunnel on TCP 53218, no users or profiles (iX500, iX100, iX110;
    /// see [`crate::ix500`]).
    VensOld,
    /// On the USB port (`lectoscan-usb`): nothing is searched, paired or shown on the panel.
    Usb,
    /// Another maker's scanner (`lectoscan-device`): what it can do it says itself.
    Other,
}

/// The order of calls that opens a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Connect {
    /// ScanSnap Home 4.1 with an iX1600 (our captures): `0x0410`, `0x12` twice, `0x11`, scan
    /// channel, `0x13`, `0x11`, `0x0210`, `0x0100`, `0x30`.
    Ix1600,
    /// ScanSnap Home with an iX1500 (scansnack `docs/protocol-ix1500.md`, "App start / connect";
    /// `device.py` `Session.open`, `control.py` `Control.connect`): scan channel A with its
    /// initialisation, `0x13`, `0x0100`, `0x0210`, `0x11`, then A closed and a new scan
    /// channel B that only polls `C2`.
    Ix1500,
}

/// The pairing sequence (writing the user list in the pairing state).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pairing {
    /// iX1600 (our captures): `0x12`, `0x11` flag 5, `0x0100`, `0x0110`, `0x0100`; finished with
    /// `0x12`, `0x11` flag 0.
    Ix1600,
    /// iX1500 (scansnack `docs/protocol-ix1500.md`, "Pairing" and "Creating our own user and
    /// profile"; `control.py` `handshake`, `claim`, `finish_pairing`): scan channel open, `0x30`,
    /// `0x12`, `0x11` flag 5, `0x0210`, `0x0100`, `0x0110`, `0x0210`; finished with `0x30`,
    /// `0x12`, `0x11` flag 0.
    Ix1500,
}

/// What the little-endian length field of a `0x41` call counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JsonLength {
    /// JSON length + 16, also 16 without JSON (ScanSnap Home with the iX1600; with the plain
    /// length the iX1600 refused `0x0110`).
    PlusHeader,
    /// The JSON length itself, 0 without JSON (ScanSnap Home with the iX1500: scansnack
    /// `tests/fixtures/captures/01_pairing.json`, every `0x41` request; `control.py` `json_body`).
    Exact,
}

/// The `E9`/`D4` blocks a model is sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Blocks {
    /// The iX1600 capture, colour always (see [`crate::ScanSettings::window_block`]).
    Ix1600,
    /// scansnack's iX1500 blocks (`scanner.py` `window_block`, `mode_block`, `_MODE_TEMPLATE`).
    Ix1500,
}

/// One scanner model and what differs on the wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Model {
    /// Product name as the discovery reply gives it, e.g. `ScanSnap iX1600`.
    pub name: &'static str,
    /// The short name found in every name the scanner gives (discovery, `0x13`, INQUIRY).
    pub short: &'static str,
    /// The network dialect of the search.
    pub dialect: Dialect,
    /// How the PC talks to it after the search.
    pub api: Api,
    /// Whether Lectoscan was tried on a real device of this model.
    pub tested: bool,
    /// How a session is opened.
    pub connect: Connect,
    /// How pairing writes the user list.
    pub pairing: Pairing,
    /// The length field of `0x41` calls.
    pub json_length: JsonLength,
    /// Allocation length of the `12 01 f0` VPD read.
    pub vpd_len: u8,
    /// Scan channel set-up: VPD before `E7` (iX1500) or after it (iX1600).
    pub vpd_first: bool,
    /// Scan channel set-up ends with a second `C2` of 0x20 bytes (iX1600).
    pub second_status: bool,
    /// The scan job sends `F1 0F 01` after the first `D5`.
    pub has_f1: bool,
    /// The scan job sends a second `D5` after `D4`.
    pub second_open: bool,
    /// The scan job asks `REQUEST SENSE` once after `D4`, before the first `E0`.
    pub sense_after_mode: bool,
    /// `0x0610` (select profile) before every scan, button scans too, right after a `0x0100`
    /// read; without it `D5` fails with 3/80/33 (iX1500).
    pub select_every_scan: bool,
    /// The scanner answers `0x0200` (the profile chosen on the panel).
    pub panel_choice: bool,
    /// Whether the scanner saves scans to a shared folder by itself (iX1600, iX2500).
    pub network_folder: bool,
    /// Image info read after each side (iX1600) or once per sheet for the side that ended last.
    pub info_per_side: bool,
    /// With double feed detection on, the status (`C2`, 0x20 bytes) is read after each sheet:
    /// the iX1600 reports an overlap there (byte 6 bit 0, error code in byte 7) and reads the
    /// sheet to the end, as a ScanSnap Home capture showed.
    pub status_after_sheet: bool,
    /// The parameter blocks.
    pub blocks: Blocks,
    /// Height of the scan area in `E9`, 1/1200 inch.
    pub scan_height: u32,
    /// Width of the scan area in `E9`, 1/1200 inch.
    pub scan_width: u32,
    /// How the Scan button is signalled.
    pub button: ButtonSignal,
    /// Flag word of the keep-alive probe (seq 1).
    pub heartbeat_flag: u16,
    /// The keep-alive probe carries the port it is sent from (iX1500) instead of `0x00ff`.
    pub heartbeat_port: bool,
    /// Resolutions the scanner takes, in dpi.
    pub dpis: &'static [u16],
    /// Both sides are read in one pass.
    pub duplex: bool,
    /// The double feed detection can be switched off. Otherwise it stays as the captured block
    /// has it, whatever the profile says.
    pub double_feed_switch: bool,
    /// Pages arrive turned upside down and must be turned by 180 degrees.
    pub upside_down: bool,
    /// Every complete scan is known to go on past the paper with a strip of the plain feeder, so a
    /// scan with paper at its end lost a part (seen on the iX1600's scans only).
    pub feeder_after_paper: bool,
    /// The page counters can be read with `D9`.
    pub counters: bool,
}

/// The ScanSnap iX1600: the model Lectoscan was written and tested with.
pub const IX1600: Model = Model {
    name: "ScanSnap iX1600",
    short: "iX1600",
    dialect: Dialect::Ssnr,
    api: Api::Ssnr,
    tested: true,
    connect: Connect::Ix1600,
    pairing: Pairing::Ix1600,
    json_length: JsonLength::PlusHeader,
    vpd_len: 0x8B,
    vpd_first: false,
    second_status: true,
    has_f1: true,
    second_open: true,
    sense_after_mode: false,
    select_every_scan: false,
    panel_choice: true,
    network_folder: true,
    info_per_side: true,
    status_after_sheet: true,
    blocks: Blocks::Ix1600,
    scan_height: 0x45A4,
    scan_width: 0x28D0,
    button: ButtonSignal::Status,
    heartbeat_flag: 0x0100,
    heartbeat_port: false,
    dpis: &[150, 200, 300, 600],
    duplex: true,
    double_feed_switch: true,
    upside_down: false,
    feeder_after_paper: true,
    counters: true,
};

/// The ScanSnap iX1500, from scansnack's write-up and code (tested by a user on firmware `0Y00`).
pub const IX1500: Model = Model {
    name: "ScanSnap iX1500",
    short: "iX1500",
    dialect: Dialect::Ssnr,
    api: Api::Ssnr,
    tested: true,
    connect: Connect::Ix1500,
    pairing: Pairing::Ix1500,
    json_length: JsonLength::Exact,
    // protocol-ix1500.md "Initialising a new connection": `12 01 f0` (0x90 B); scsi.py open_session
    vpd_len: 0x90,
    vpd_first: true,
    second_status: false,
    // protocol-ix1500.md "Scan sequence" and scanner.py Scanner.scan: D5, D8, E9, D4, 03, E0 ...
    has_f1: false,
    second_open: false,
    sense_after_mode: true,
    // protocol-ix1500.md "Sense codes" (3/80/33) and "Scan"; device.py Device._scan
    select_every_scan: true,
    // ix1600-notes.md: "The iX1500 write-up has no 0x0410 and no 0x0200"
    panel_choice: false,
    network_folder: false,
    // scanner.py Scanner.scan: one image info per sheet, for the side read last
    info_per_side: false,
    // a double feed shows only there: byte 6 bit 0, code 0x55, as on the iX1600 (six of them
    // captured by an owner, scansnack issue 24)
    status_after_sheet: true,
    blocks: Blocks::Ix1500,
    // protocol-ix1500.md "Scan sequence": scan area 0x28D0 x 0x44DC
    scan_height: 0x44DC,
    scan_width: 0x28D0,
    // protocol-ix1500.md "Scan button on the touch panel"; button.py
    button: ButtonSignal::Udp,
    // protocol-ix1500.md "Discovery and heartbeat"; discovery.py HEARTBEAT_FLAG and Heartbeat
    heartbeat_flag: 0x1000,
    heartbeat_port: true,
    // scanner.py VERIFIED (gray/150, color/600 from captures) and the derived blocks in between
    dpis: &[150, 200, 300, 600],
    duplex: true,
    // which byte of its `D4` block switches it is not known (see `ScanMode::mode_block_for`)
    double_feed_switch: false,
    // device.py Device.__init__: "rotated by 180 degrees (live test 2026-10-29, front and back)"
    upside_down: true,
    feeder_after_paper: false,
    // D9 was captured on the iX1600 only; scansnack never sends it
    counters: false,
};

/// The ScanSnap iX2500, from snapctl's protocol description (tested by a user on firmware `0Y00`). The fields
/// of the `ssNR` tunnel (connect, pairing, blocks, heights, keep-alive) do not apply to it: its
/// sessions, pairing and scans run through [`crate::ix2500`].
pub const IX2500: Model = Model {
    name: "ScanSnap iX2500",
    short: "iX2500",
    // protocol.md section 2: the `ssNR` probe is answered (164 bytes), `VENS` is not
    dialect: Dialect::Ssnr,
    // protocol.md sections 1 and 3: HTTPS on 443 only, 53218/53219 refuse connections
    api: Api::Https,
    tested: true,
    connect: Connect::Ix1600,
    pairing: Pairing::Ix1600,
    json_length: JsonLength::PlusHeader,
    vpd_len: 0x8B,
    vpd_first: false,
    second_status: false,
    has_f1: false,
    second_open: false,
    sense_after_mode: false,
    select_every_scan: false,
    // protocol.md section 15: whether the scanner applies the profile chosen on the panel is
    // open; `profiles/scan-profile` names it, but Lectoscan does not follow it yet
    panel_choice: false,
    // profiles with a shared folder in the shape ScanSnap Home writes them on an iX2500
    // (`ix2500::folder_profile`), seen working on a real one with another tool
    network_folder: true,
    info_per_side: true,
    status_after_sheet: false,
    blocks: Blocks::Ix1600,
    // protocol.md section 10.1: the window is fixed (10368 x 24240 in 1/1200 inch)
    scan_height: 24240,
    scan_width: 10368,
    // protocol.md section 13.2: a rising byte 4 bit 0x01 (or 0x20) of the hardware status
    button: ButtonSignal::Status,
    heartbeat_flag: 0x0100,
    heartbeat_port: false,
    // protocol.md section 10.5: `resolution` 150, 200, 300, 400
    dpis: &[150, 200, 300, 400],
    duplex: true,
    double_feed_switch: true,
    // protocol.md section 11.3: pages come as fed, `rotate` is always 0
    upside_down: false,
    feeder_after_paper: false,
    // protocol.md section 5.1: the parsed EEPROM holds the page counters, in a layout not
    // described yet
    counters: false,
};

/// The ScanSnap iX1300, from ix1300-wifi's `PROTOCOL.md` and scansnap-vens (tested by a
/// user). The fields of the `ssNR` tunnel (connect, pairing, JSON, VPD, blocks, keep-alive)
/// do not apply to it: its sessions and scans run through [`crate::ix1300`].
pub const IX1300: Model = Model {
    name: "ScanSnap iX1300",
    short: "iX1300",
    // PROTOCOL.md 4 and 5.2: the `VENS` key, the 144-byte search reply
    dialect: Dialect::Vens,
    api: Api::VensNew,
    tested: true,
    connect: Connect::Ix1600,
    pairing: Pairing::Ix1600,
    json_length: JsonLength::PlusHeader,
    vpd_len: 0x8B,
    vpd_first: false,
    second_status: false,
    has_f1: false,
    second_open: false,
    sense_after_mode: false,
    select_every_scan: false,
    // no touch panel, no profiles on the scanner (docs/scanners-scansnap-wifi.md)
    panel_choice: false,
    network_folder: false,
    // PROTOCOL.md 8.4: the pixel size is read after each side
    info_per_side: true,
    status_after_sheet: false,
    blocks: Blocks::Ix1600,
    // PROTOCOL.md 8.2: window width 0x2880, automatic length 0xA543 (895.5 mm)
    scan_height: 0xA543,
    scan_width: 0x2880,
    // PROTOCOL.md 6: a trigger datagram to the port given in the reservation
    button: ButtonSignal::Udp,
    // PROTOCOL.md 5.1: the keep-alive carries the interface version 0x0010
    heartbeat_flag: 0x0010,
    heartbeat_port: false,
    // PROTOCOL.md 8.2: 300 dpi tested, the descriptor bytes for 150, 200 and 600 given [NV]
    dpis: &[150, 200, 300, 600],
    // PROTOCOL.md 8.1: both sides are read for every sheet
    duplex: true,
    double_feed_switch: true,
    // PROTOCOL.md 8.9: "The images are upside down, as for the top chute"
    upside_down: true,
    feeder_after_paper: false,
    // no page counter read is documented for the iX1300
    counters: false,
};

/// The ScanSnap iX500, from scansnack's write-up (`docs/protocol-ix500.md`, commit `cf3464f`)
/// and code (tested by a user on firmware `0Y00`). The fields of the `ssNR` tunnel (connect, pairing, JSON,
/// VPD, blocks) do not apply: sessions and scans run through `lectoscan_net`'s `ix500` module
/// with the blocks of [`crate::ix500`].
pub const IX500: Model = Model {
    name: "ScanSnap iX500",
    short: "iX500",
    // protocol-ix500.md "Discovery and heartbeat": only the `VENS` probe is answered (132 B)
    dialect: Dialect::Vens,
    api: Api::VensOld,
    tested: true,
    connect: Connect::Ix1600,
    pairing: Pairing::Ix1600,
    json_length: JsonLength::PlusHeader,
    vpd_len: 0x90,
    vpd_first: false,
    second_status: false,
    has_f1: false,
    second_open: false,
    sense_after_mode: true,
    select_every_scan: false,
    // no users or profiles on the scanner (protocol-ix500.md summary)
    panel_choice: false,
    network_folder: false,
    // scanner.py Scanner.scan: one image info per sheet, read with the back's index
    info_per_side: false,
    status_after_sheet: false,
    blocks: Blocks::Ix1500,
    // scanner.py PAGE_SIZES["auto"]
    scan_height: 0x44DC,
    scan_width: 0x28D0,
    // protocol-ix500.md "Notifications": event 0x01 to port 55265 of the registered host; the
    // press also shows in the `C2` status (open-scansnap AGENTS.md, "Sensor probe")
    button: ButtonSignal::Udp,
    // protocol-ix500.md "Discovery and heartbeat": seq 1, flag 0x1000, from the host's port
    heartbeat_flag: 0x1000,
    heartbeat_port: true,
    // scanner.py DPIS
    dpis: &[150, 200, 300, 600],
    // protocol-ix500.md "Scan sequence": the iX500 always reads both sides
    duplex: true,
    double_feed_switch: true,
    // protocol-ix500.md "Scan sequence": "Pages arrive rotated by 180 degrees"
    upside_down: true,
    feeder_after_paper: false,
    // protocol-ix500.md "Device info": `d9 00 00 00 20 00`, u32 total pages, then two u32
    counters: true,
};

/// The ScanSnap iX100, from scansnack's iX100 write-up (pull request #31, commit `63fb953`,
/// `docs/protocol-ix100.md`; tested by a user): simplex, one sheet at a time, only the
/// captured 300 dpi blocks. As [`IX500`], the `ssNR` fields do not apply.
pub const IX100: Model = Model {
    name: "ScanSnap iX100",
    short: "iX100",
    // protocol-ix100.md "Discovery": the iX500 layout, 132 B
    dialect: Dialect::Vens,
    api: Api::VensOld,
    tested: true,
    connect: Connect::Ix1600,
    pairing: Pairing::Ix1600,
    json_length: JsonLength::PlusHeader,
    vpd_len: 0x90,
    vpd_first: false,
    second_status: false,
    has_f1: false,
    second_open: false,
    sense_after_mode: true,
    select_every_scan: false,
    panel_choice: false,
    network_folder: false,
    info_per_side: true,
    status_after_sheet: false,
    blocks: Blocks::Ix1500,
    // protocol-ix100.md "Window block": 0x2880 x 0xA543
    scan_height: 0xA543,
    scan_width: 0x2880,
    // protocol-ix100.md "Button and power notices": event 0x01 like the iX500; the summary of
    // docs/scanners-scansnap-wifi.md also names C2 byte 4 bit 0 while a sheet is awaited
    button: ButtonSignal::Udp,
    heartbeat_flag: 0x1000,
    heartbeat_port: true,
    // protocol-ix100.md "Window block": "Only the captured 300 dpi/auto case is verified"
    dpis: &[300],
    // protocol-ix100.md summary: "The iX100 is simplex"
    duplex: false,
    // see `ix500::mode_block`
    double_feed_switch: false,
    // ix100/device.py Device: rotate=True by default, as for the iX500 (not stated in the
    // write-up)
    upside_down: true,
    feeder_after_paper: false,
    // D9 is described for the iX500 only
    counters: false,
};

/// The ScanSnap iX110: an iX100 with USB-C and the same Wi-Fi (vendor pages, see
/// `docs/scanners-scansnap-wifi.md`); taken to speak exactly as the [`IX100`] (a guess: no
/// source has seen one on the network).
pub const IX110: Model = Model {
    name: "ScanSnap iX110",
    short: "iX110",
    tested: false,
    ..IX100
};

/// Every model Lectoscan can connect to.
pub const KNOWN: [&Model; 7] = [&IX1600, &IX1500, &IX2500, &IX1300, &IX500, &IX100, &IX110];

/// `base` on the USB port. Over the network its other fields say nothing here.
const fn on_usb(base: Model) -> Model {
    Model {
        api: Api::Usb,
        tested: false,
        panel_choice: false,
        network_folder: false,
        // the classic command set reads the Scan button from the `C2` status
        button: ButtonSignal::Status,
        dpis: &[150, 200, 300, 600],
        double_feed_switch: true,
        feeder_after_paper: false,
        counters: false,
        ..base
    }
}

/// The ScanSnaps `lectoscan-usb` knows (`classic::USB_MODELS`).
static ON_USB: [Model; 9] = [
    Model {
        tested: true,
        // named after a press, as over the network
        panel_choice: true,
        // the page length mode brings a margin after the paper (seen on every scan)
        feeder_after_paper: true,
        ..on_usb(IX1600)
    },
    Model {
        panel_choice: true,
        ..on_usb(IX1500)
    },
    // no Wi-Fi, otherwise an iX1500
    Model {
        name: "ScanSnap iX1400",
        short: "iX1400",
        ..on_usb(IX1500)
    },
    on_usb(IX1300),
    on_usb(IX500),
    on_usb(IX100),
    // never had Wi-Fi
    Model {
        name: "ScanSnap S1500",
        tested: true,
        short: "S1500",
        ..on_usb(IX500)
    },
    Model {
        name: "ScanSnap S510",
        short: "S510",
        double_feed_switch: false,
        ..on_usb(IX500)
    },
    Model {
        name: "ScanSnap S500",
        tested: true,
        short: "S500",
        double_feed_switch: false,
        ..on_usb(IX500)
    },
];

/// A scanner of another maker, called `name`. The network's fields say nothing here.
pub fn other_maker(name: &'static str, both_sides: bool) -> Model {
    Model {
        name,
        short: name,
        api: Api::Other,
        tested: false,
        duplex: both_sides,
        upside_down: false,
        double_feed_switch: false,
        ..on_usb(IX1600)
    }
}

impl Model {
    /// The model called `name` (`ScanSnap iX1600`) when it is connected over USB.
    pub fn over_usb(name: &str) -> Option<&'static Model> {
        ON_USB.iter().find(|m| m.name == name)
    }

    /// The known model named in `text` (a product name such as `ScanSnap iX1500`, a device name
    /// such as `iX1500-TEST000000`, an INQUIRY product field): the short name must stand as a
    /// word of its own, case ignored. `None` for every other text.
    pub fn by_name(text: &str) -> Option<&'static Model> {
        let words: Vec<&str> = text
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|w| !w.is_empty())
            .collect();
        KNOWN
            .into_iter()
            .find(|m| words.iter().any(|w| w.eq_ignore_ascii_case(m.short)))
    }

    /// Whether `dpi` is one of the model's resolutions.
    pub fn takes_dpi(&self, dpi: u16) -> bool {
        self.dpis.contains(&dpi)
    }

    /// Highest resolution in dpi.
    pub fn max_dpi(&self) -> u16 {
        self.dpis.iter().copied().max().unwrap_or(300)
    }

    /// `dpi` if the model takes it, else the closest resolution it takes (the higher one of
    /// two equally close): 600 dpi becomes 400 on the iX2500.
    pub fn nearest_dpi(&self, dpi: u16) -> u16 {
        if self.takes_dpi(dpi) {
            return dpi;
        }
        self.dpis
            .iter()
            .copied()
            .min_by_key(|&d| (d.abs_diff(dpi), std::cmp::Reverse(d)))
            .unwrap_or(dpi)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_recognised_from_every_source() {
        for text in [
            "ScanSnap iX1600",
            "ScanSnap iX1600 ",
            "iX1600-TEST000001",
            "IX1600",
        ] {
            assert_eq!(Model::by_name(text), Some(&IX1600), "{text}");
        }
        for text in ["ScanSnap iX1500", "ScanSnap iX1500 ", "iX1500-TEST000000"] {
            assert_eq!(Model::by_name(text), Some(&IX1500), "{text}");
        }
    }

    #[test]
    fn other_models_are_unknown() {
        for text in [
            "",
            "ScanSnap iX5000",
            "ScanSnap iX13000",
            "ScanSnap iX25000",
            "ScanSnap iX15000",
            "ScanSnap iX150",
            "XiX1500",
        ] {
            assert_eq!(Model::by_name(text), None, "{text}");
        }
    }

    #[test]
    fn known_models_answer_the_ssnr_search() {
        for m in KNOWN
            .into_iter()
            .filter(|m| !matches!(m.api, Api::VensNew | Api::VensOld))
        {
            assert_eq!(m.dialect, Dialect::Ssnr);
            assert!(m.name.ends_with(m.short));
            assert!(m.takes_dpi(300) && !m.takes_dpi(250));
        }
        assert_eq!((IX1600.max_dpi(), IX1500.max_dpi()), (600, 600));
        assert_eq!((IX1600.api, IX1500.api), (Api::Ssnr, Api::Ssnr));
    }

    #[test]
    fn the_ix2500_is_known_and_speaks_https() {
        for text in ["ScanSnap iX2500", "ScanSnap iX2500 ", "iX2500-TEST000002"] {
            assert_eq!(Model::by_name(text), Some(&IX2500), "{text}");
        }
        assert_eq!(IX2500.api, Api::Https);
        assert_eq!(
            (IX2500.tested, IX2500.counters, IX2500.panel_choice),
            (true, false, false)
        );
        assert_eq!(IX2500.max_dpi(), 400);
        assert_eq!(IX2500.button, ButtonSignal::Status);
    }

    #[test]
    fn the_ix1300_is_known_and_speaks_the_newer_vens() {
        for text in [
            "ScanSnap iX1300",
            "iX1300-TEST000013",
            "FUJITSU ScanSnap iX1300 0J00",
        ] {
            assert_eq!(Model::by_name(text), Some(&IX1300), "{text}");
        }
        assert_eq!((IX1300.dialect, IX1300.api), (Dialect::Vens, Api::VensNew));
        assert_eq!(IX1300.button, ButtonSignal::Udp);
        assert_eq!(
            (IX1300.tested, IX1300.counters, IX1300.panel_choice),
            (true, false, false)
        );
        assert_eq!((IX1300.upside_down, IX1300.duplex), (true, true));
        assert_eq!(IX1300.max_dpi(), 600);
    }

    #[test]
    fn resolutions_are_brought_to_what_the_model_takes() {
        assert_eq!(IX2500.nearest_dpi(600), 400);
        assert_eq!(IX2500.nearest_dpi(300), 300);
        assert_eq!(IX2500.nearest_dpi(100), 150);
        assert_eq!(IX2500.nearest_dpi(250), 300);
        for d in [150, 200, 300, 600] {
            assert_eq!(IX1600.nearest_dpi(d), d);
        }
    }

    #[test]
    fn the_older_vens_models_are_known() {
        for (text, m) in [
            ("ScanSnap iX500", &IX500),
            ("ScanSnap iX500  ", &IX500),
            ("iX500-TEST000005", &IX500),
            ("ScanSnap iX100", &IX100),
            ("iX100-TEST000010", &IX100),
            ("ScanSnap iX110", &IX110),
        ] {
            assert_eq!(Model::by_name(text), Some(m), "{text}");
            assert_eq!(m.dialect, Dialect::Vens);
            assert_eq!(m.api, Api::VensOld);
            assert_eq!(m.tested, *m != IX110, "{text}");
        }
        assert_eq!(
            (IX500.duplex, IX100.duplex, IX110.duplex),
            (true, false, false)
        );
        assert_eq!(IX100.nearest_dpi(600), 300);
        assert_eq!(IX500.max_dpi(), 600);
        assert_eq!(
            (IX500.upside_down, IX500.counters, IX100.counters),
            (true, true, false)
        );
    }

    #[test]
    fn the_differences_of_the_ix1500() {
        // scansnack docs/protocol-ix1500.md and ix1600-notes.md ("Known differences")
        assert_eq!((IX1600.vpd_len, IX1500.vpd_len), (0x8B, 0x90));
        assert_eq!((IX1600.has_f1, IX1500.has_f1), (true, false));
        assert_eq!((IX1600.scan_height, IX1500.scan_height), (0x45A4, 0x44DC));
        assert_eq!(IX1600.button, ButtonSignal::Status);
        assert_eq!(IX1500.button, ButtonSignal::Udp);
        assert_eq!((IX1600.tested, IX1500.tested), (true, true));
        // over USB: what somebody has scanned with
        let tried: Vec<&str> = ON_USB
            .iter()
            .filter(|m| m.tested)
            .map(|m| m.short)
            .collect();
        assert_eq!(tried, ["iX1600", "S1500", "S500"]);
    }

    #[test]
    fn every_usb_scanner_has_its_model() {
        for u in crate::classic::USB_MODELS {
            let m = Model::over_usb(u.name).unwrap_or_else(|| panic!("{} missing", u.name));
            assert_eq!(
                (m.api, m.counters, m.panel_choice),
                (Api::Usb, false, u.panel)
            );
            assert!(m.name.ends_with(m.short));
            assert_eq!(m.double_feed_switch, u.ultrasound, "{}", u.name);
        }
        assert_eq!(ON_USB.len(), crate::classic::USB_MODELS.len());
        assert!(!Model::over_usb("ScanSnap iX100").unwrap().duplex);
        // only the network's models are found by the names a scanner gives there
        assert_eq!(Model::by_name("iX1600").unwrap().api, Api::Ssnr);
    }
}
