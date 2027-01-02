# Other ScanSnap models over Wi-Fi: what Lectoscan could support

Research notes from 2026-12-13. The question: which ScanSnap models besides the iX1600 could Lectoscan
drive over the network, and what is known about how each one talks. Sources are open-source
reverse-engineering projects, vendor (PFU/Ricoh) pages and our own iX1600 work
([`protocol/ix1600-notes.md`](protocol/ix1600-notes.md)). No code was copied for these notes, and none
may be from the projects that are GPL or have no license (see [Licenses](#licenses-of-the-sources)); the
iX1500 and iX2500 support later took code from MIT projects, credited in `THIRD_PARTY_NOTICES.md`.

Every claim is marked with how certain it is:

| Mark | Meaning |
| --- | --- |
| **code** | an open-source client implements it and its authors report it working on the real device |
| **capture** | seen in packet captures (ours, or described in a public write-up) |
| **doc** | vendor documentation or vendor spec page |
| **derived** | my own conclusion from comparing the sources above |
| **guess** | plausible, nothing confirms it |

Numbers in square brackets point to the [References](#references).

## Summary

| Model | Wi-Fi | PC software | Touch panel, users on the scanner | Dialect on the wire | Public work | Chance for Lectoscan |
| --- | --- | --- | --- | --- | --- | --- |
| iX1600 | yes, 802.11a/b/g/n/ac [8] | ScanSnap Home | yes, 4.3", user list + profiles | `ssNR` | Lectoscan; panelbeater #23 [4] | supported |
| iX1500 | yes, 802.11a/b/g/n/ac [9] | ScanSnap Home | yes, 4.3", user list + profiles | `ssNR` [1] | scansnack [1], panelbeater [4] | **high** |
| iX2500 | yes, 802.11a/b/g/n/ac/ax, WPA3, "TLS 1.3" [10] | ScanSnap Home | yes, 5", same user selection as iX1500/iX1600 [11] | `ssNR` search, then a JSON API over HTTPS [35] | snapctl [35] | supported since 0.1.3, tested by a user |
| iX1300 | yes, 802.11a/b/g/n/ac [12] | ScanSnap Home (earlier also ScanSnap Manager [14]) | no, one Scan button | `VENS`, newer layout [5] | ix1300-wifi [5], scansnap-vens [6], panelbeater fork [7] | supported since 0.1.3, untested |
| iX500 | yes, 802.11b/g/n, 2.4 GHz only [13] | ScanSnap Home now; ScanSnap Manager + ScanSnap Connect Application before [15][16] | no, one Scan button | `VENS`, older layout [2] | scansnack [2], bramheerink/scansnap [17], AirScap [18], Open ScanSnap [36] | supported since 0.1.3, untested |
| iX100 / iX110 | yes, 802.11b/g/n, 2.4 GHz [19][20] | ScanSnap Home (earlier ScanSnap Manager [14]) | no, one Scan button; battery, simplex, manual feed | `VENS`, with password [3] | scansnack PR #31 (open) [3], hgjazhgj driver [21] | supported since 0.1.3; the iX100 confirmed by a user with 0.11.4 (issue #15), the iX110 by guess and untested |
| iX1400 | no, USB only [11] | ScanSnap Home | no | – | – | none over the network |
| iX2400 | no, USB only [11] | ScanSnap Home | no | – | – | none over the network |
| S1300i, S1100i | no, USB only [22] | ScanSnap Home [23] | no | – | – | none over the network |
| SV600 | no, USB only [24] | ScanSnap Home | no | – | – | none over the network |
| ScanSnap N1800 | Ethernet network scanner, own system [22] | own admin tools | own panel | not examined | none | low, out of scope |
| fi-7300NX, fi-8xxx, SP-11xxN | Wi-Fi and/or Ethernet [25] | PaperStream IP, PaperStream NX Manager | fi-7300NX: yes | PaperStream network protocol, unrelated | none found [26] | low, out of scope |
| ScanSnap Cloud (direct mode) | scanner to vendor cloud | – | – | HTTPS to PFU servers | – | not applicable |

"USB only" models could only be reached with a USB transport, which Lectoscan does not have. SANE
already drives most of them over USB (`fujitsu` backend: iX1300/iX1400/iX1500/iX1600/iX2400 listed,
iX1400 and iX2400 "untested"; `epjitsu`: S1300i, S1100i; SV600 "unsupported") [27].

## The three dialects

All network-capable ScanSnaps examined so far share one skeleton: UDP 52217 for discovery and
keep-alive, TCP 53219 for control (one TCP connection per command, 16-byte greeting), TCP 53218 for a
tunnel of SCSI-like commands, no TLS, big endian [1][2][5]. They differ in the 4-byte magic and in what
the control channel carries.

ScanSnap Home sends three discovery probes at start-up, tagged `VENS` (flag 0x0010), `ssNR` (flag
0x0100) and `V2ss` (flag 0x1000), three times 0.3 s apart [1] (**capture**). Our two captures of
ScanSnap Home's start with an iX1600 (2026-12-12) show `VENS` then `ssNR` in the same millisecond,
unicast, and no `V2ss` (**capture**). The iX500 answers only `VENS` [2] (**capture**). Which model
answers `V2ss` is not known; the iX2500 is the obvious candidate (**guess**).

Since 2026-12-14 Lectoscan's search sends all three probes (`VENS`, `ssNR`, `V2ss`, three rounds 0.3 s
apart) and reads the `ssNR` reply, both `VENS` layouts and, by guess, a `V2ss` reply in the same
layout; other replies are kept as "unknown ScanSnap". The `ssNR` scanners and, since 0.1.3, the
iX1300 (newer `VENS` reply without a password) are connected to; the others show as "not supported
yet". `lectoscan find --all` prints every reply with a redacted hex dump
for a report. Details: [`protocol/ix1600-notes.md`](protocol/ix1600-notes.md#discovery-with-all-three-probes-2026-12-14).
Not yet tested against any real `VENS` or `V2ss` scanner.

| | `ssNR` (iX1500, iX1600) | `VENS` newer (iX1300) | `VENS` older (iX500, iX100) |
| --- | --- | --- | --- |
| Discovery reply | 144 B, serial at 132 [1] | 144 B, serial at 132, password flag at 12, TLS flag at 36 bit 3 (NV) [5] | 132 B, serial only inside the name at 40 [2][3] |
| Interface version | – | 0x0010 [5] | 6 (iX500 fw 0U00, iX100 fw 0V00), 4 (iX500 fw 0M00) [2][3] |
| Registration `0x11` | 352 B body, no secret; host must be added to the user list and selected on the panel [1] | 96 B body: host IP, trigger port, encoded password (if set), time, host ID, UTC offset [5] | 96 B body, same layout, encoded Wi-Fi password (default: last 4 digits of the serial) [2][3] |
| Who may connect | user selected on the touch panel (`fffffff9` otherwise) | host ID registered in the scanner (`-6` otherwise); USB setup or `DC` command writes it [5][6] | host ID in the scanner's host table (`-7` otherwise); only ScanSnap Home's USB Wi-Fi setup writes it [2] |
| JSON calls `0x41` (users, profiles) | yes | no | no |
| Scan button | iX1500: UDP datagram from the panel [1]; iX1600: C2 byte 14 bit 5 (ours) | UDP 48 B notice, code 0x01, to the trigger port; long press flag at byte 14 bit 5 [5] | iX500: UDP 48 B notice code 0x01 to port 55265 [2]; iX100: C2 byte 4 bit 0 while waiting for a sheet [28] |
| Keep-alive | probe with seq 1, ~11 s (panelbeater #23 [4]) | probe with seq 1 every 15 s, up to 3 per interval [5] | 3 probes every ~30 s [2][3] |
| `C2` status length | 0x30 | 0x30, registered host ID at 0x20..0x27 [5] | 0x20 [2][3] |
| Scan channel header | host IP in the extra field | host IP at frame offset 24 (= the same field) [5] | extra field 0 [2][3] |
| Scan commands | D5, F1 (iX1600 only), D8, E9, D4, D5, E0, READ, 03, D6 | D8, E9, D4, C2, D5, E0, READ, 03, D6 [5] | C2, D5, D8, E9, D4, E0, READ, 03, D6 [2][3] |
| Pages | complete JPEGs | complete JPEGs, always padded to the window length; real height in image info [5] | complete JPEGs, rotated 180° [2] |
| Gray | iX1600: color only, converted on the PC (ours) | descriptor byte 6 = 02 (NV) [5] | always color, converted on the host [2] |

**derived:** the 0x11 body layout is the same in all three write-ups once the offsets are counted from
the same place: host IP at frame offset 44, notification port at 48, password at 52..100, time at 100,
host ID at 108, UTC offset at 116 [2][3][5][21]. Our iX1600 registration also has the host ID at body
offset 76 (= frame 108). So one registration builder with per-dialect fields is realistic.

**derived:** the `ssNR` scan-channel header (32 B header with host IP in the extra field, then
`cdb_len | in_len | out_len | 0 | cdb[16]`) gives exactly the 64-byte request layout described for the
iX1300 [5]. Lectoscan's SCSI tunnel code should work for `VENS` models with only the magic and the IP
field changed.

## Per-model notes

### iX1600 (supported)

What Lectoscan does today. An independent capture of ScanSnap Home with an iX1600, posted in
panelbeater issue #23, shows the same order as our notes (0x11, 0x13, 0x41 session write, user read,
0x12, 0x11 flag 5, user write, 0x12, 0x11, 0x30) and the same keep-alive datagram [4] (**capture**).
That issue also reports that the panel button did not work for panelbeater on the iX1600 while
host-started scans did; Lectoscan solved this (C2 byte 14).

### iX1500: high

- Wi-Fi 802.11a/b/g/n/ac, 4.3" touch panel [9] (**doc**). ScanSnap Home; discontinued, ScanSnap Home
  still supports it [23] (**doc**).
- Same `ssNR` framing, ports, registration, user list and profiles (0x41 calls 0x0100, 0x0110, 0x0210,
  0x0610, 0x0810) [1] (**code**, scansnack; also panelbeater [4]).
- Known differences from the iX1600 (from [1] and our notes): no `0x0410` and no `0x0200` seen; INQUIRY
  VPD `12 01 f0` length 0x90 instead of 0x8B; no `F1 0F 01`; E9 height `0x44DC` instead of `0x45A4`;
  the panel's Scan button arrives as a UDP datagram to the host port (the iX1600 sets a C2 bit instead);
  a gray D4 block exists, but the JPEG still has three channels [1] (**code**).
- After ScanSnap Home wrote the list, 0x0100 can have only `profiles` and `version` 1, no `conn_user`. An
  owner saw the scanner take a 0x0110 with those profiles, one user, `select` all zeros and an own profile at
  the end, and scan with it (scansnack issue #19, pull request #38). Pairing does the same
  (`users::build_first_list`), only on the iX1500, when `conn_user` is missing or nobody is selected (all zeros, as
  after a reset: the same owner's `claim` worked there). Without a profile the panel offers our user for choosing
  not at all (issue #19). Untested with Lectoscan.
- In colour at 600 dpi the scan is filled up with flat grey (128) behind a short sheet (scansnack pull request
  #39). It is taken off before the paper is looked for (`crop::without_fill`).
- panelbeater issue #24: an iX1500 can answer 0x0100 without `conn_user` [4]; issue #21: on a scanner
  set up only with ScanSnap Cloud, the session must be opened as the selected profile's `user_id` [4]
  (**code**, user reports). Lectoscan's user-list code must tolerate both.
- Code changes: make `F1` optional, accept 0x90 VPD, per-model E9/D4 heights, listen for the UDP button
  datagram in `watch.rs` in addition to C2.
- **Built (2026-12-19), works on a real device (firmware `AB00`, issue #18, 2027-01-01):** `lectoscan_proto::model::IX1500` holds every
  difference with its place in scansnack (`docs/protocol-ix1500.md` and `src/scansnap/adapters/ix1500/`
  at commit `cf3464f`): connect sequence (scan channel A with INQUIRY, VPD 0x90, `E7`, `C2`;
  `0x13`, `0x0100`, `0x0210`, `0x11`; then channel B with `C2` only; keep-alive flag `0x1000` with its
  own port), JSON calls with the exact JSON length (as in scansnack's pairing capture), pairing
  `0x30`/`0x12`/`0x11` flag 5/`0x0210`/`0x0100`/`0x0110`/`0x0210` and the finish `0x30`/`0x12`/`0x11`,
  `0x0100` + `0x0610` before every scan (button scans too; 3/80/33 otherwise), scan `D5`, `D8`, `E9`,
  `D4`, `03`, `E0`…, READ length 0x20000 (0x300000 for gray/150), one image info per sheet, scansnack's
  `D4` template with colour or gray, pages turned by 180°, the Scan button as a UDP notice to the
  host port (listener in the session, repeats of one press counted once). Not used on the iX1500:
  `0x0410`, `0x0200` (the profile chosen on the panel), `D9` (page counters). The model is chosen from
  the discovery reply, else the model seen last, else the `0x13` device name. The fake scanner has an
  iX1500 mode (`FakeModel::Ix1500`) that checks the exact length, refuses `F1` and a `D5` without
  `0x0610`, and sends the button notice.
- **What a tester with an iX1500 should try**: search and pair (does "Lectoscan" appear on the panel,
  does the panel leave "Processing"?), a scan from the PC, a scan with the panel's Scan button (does
  the panel stop waiting?), both sides, whether the pages come upright, gray and 150/600 dpi, several
  profiles on the panel, and a second scan right after the first. The diagnostics file tells the
  model and whether the button notice port was free (ScanSnap Home must be quit: it holds the port).
- Double feed: only in the status, as on the iX1600: `C2` after each sheet, byte 6 bit 0, error code 0x55
  in byte 7; ScanSnap Home answers with `EE` and `D8` and holds the batch until the user answers on the
  panel or in its window. The sense data say nothing. Source: an owner's captures of six double feeds,
  scansnack issue 24 and pull request 26 (2026-11-20). Lectoscan asks for the status after each sheet and
  stops; continuing the same batch from the panel is not built. Crumpled sheets can set the flag too.

### iX2500: supported since 0.1.3, tested by a user

- Report of 2026-12-27 (0.7.0, Docker on a Raspberry Pi 4, firmware `0Y00`): search, approval on the panel, a
  scan from the PC, the Scan button, both sides and orientation work. The panel shows the one profile
  "Lectoscan" and no progress during a scan. `device-info` did not name model and firmware in the
  fields Lectoscan read; it now looks for them by their shape and logs the field names if that fails.

- 2025 model; Wi-Fi 802.11a/b/g/n/ac/ax on 2.4 and 5 GHz, WPA3, vendor states "TLS 1.3" support; 5"
  touch panel; ScanSnap Home; Direct Connect Mode added by firmware in October 2025 [10] (**doc**).
- snapctl [35] (MIT, `docs/protocol.md`, read at commit `5153f31`) describes the protocol from a
  static analysis of the Android ScanSnap Home client and supervised runs against an iX2500 on
  firmware `0W00` (**code**, its author reports it working). In short: the `ssNR` search is
  answered with a 164-byte reply (product `ScanSnap iX2500`, serial at 132, occupancy at 144, the
  computer selected on the panel at 148); 53218/53219 refuse connections; everything else is a
  JSON API under `https://<scanner>/api/v2/` on TCP 443, one request per connection, with a
  self-signed certificate (P-384, no subjectAltName). Pairing asks the touch panel for an
  approval (challenge, SHA-256 response, a key per computer), then registers a "connector" and
  uploads one profile (a ZIP in a multipart body), which is what lists the computer on the panel.
  A scan is a device lock, a task carrying the SET WINDOW, MODE SELECT, SCANNER CONTROL and SEND
  structures of the USB protocol as JSON arrays, `begin`, then page metadata and JPEGs per image
  block, and a cleanup. The hardware status is the 48-byte GET HW STATUS block, in the layout the
  iX1600's `C2` status has.
- **Built (2026-12-20):** `lectoscan_proto::model::IX2500`
  (`Api::Https`), the request bodies, task, replies and profile archive in
  `lectoscan_proto::ix2500`, sessions, pairing and scans in `lectoscan_net::ix2500`. Every fact is
  marked with its section in snapctl's document.
  - Search: the existing `ssNR` probe; the 164-byte reply is a supported scanner; `lectoscan find`
    shows whether a computer uses it.
  - Trust: the SHA-256 of the certificate's SubjectPublicKeyInfo is pinned per serial number at the
    first pairing, in `ix2500.json` in the app folder (with the approved key), like SSH's
    known_hosts. Names, dates and the chain are ignored; the handshake signature is checked. A
    scanner showing another key is refused before anything secret is sent ("certificate
    changed"); the settings' Scanner card has "Forget the certificate" for a reset or a new scanner.
  - Pairing: approval on the touch panel (the setup says "confirm on the scanner's touch panel",
    up to 2 minutes), registration `Lectoscan@<computer>`, one profile named `Lectoscan`, under the
    settings lock.
  - Session: opened with the approved key, kept alive by a status read every 10 s, opened again
    when the scanner dropped it. Another computer selected on the panel is "not selected".
  - Scans: simplex or duplex, 150/200/300/400 dpi (600 becomes 400), colour from the scanner (grey
    is made on the PC as for the iX1600), double feed detection on or off, automatic size, normal
    feed; the JPEGs go into the same page pipeline (crop, straighten, OCR, PDF). Empty feeder, jam
    and double feed come back as the usual sense codes.
  - Scan button: polled in the hardware status (byte 4 bit 0x01, long press 0x20), a rising bit is a
    press.
  - Network folders (since the version after 0.12.0, tested by a user, pull request #12): profiles with
    `prof_type` 3 in the shape ScanSnap Home gives them on an iX2500, uploaded with this
    computer's profile in one `apply` (`ix2500::folder_profile`, `ix2500::write_folders`). The
    shape and what the scanner does with it come from an owner's own tool, used daily on a
    real iX2500; see `docs/advanced.md`.
  - **Not supported on the iX2500 yet** (snapctl marks them open, or Lectoscan does not need them
    yet): the page counters (in the EEPROM, layout unknown), the app's profiles on the panel and the
    profile chosen there (whether the scanner applies it is open), renaming on the panel, the user
    list commands of the command-line tool, long pages, manual and continuous feed, fixed paper
    sizes (their codes are open), grey and black-and-white made on the scanner (their encoding is
    open), "continue scanning" from the panel between batches, and the UDP notifications (never
    received from a real device yet). The approved key is not part of the app's backup: after a
    restore on another computer, pair again.
- Open questions that matter for an owner (snapctl section 15): whether the reply to the search
  goes to the probe's source port (Lectoscan's probe carries `0x00ff` where the official client puts
  its reply port; if `lectoscan find --all` shows nothing, enter the address in the settings: the
  model is then recognised by its HTTPS port), how long the approval prompt waits, whether a
  firmware update or factory reset changes the key, and whether the Scan button bit stays set long
  enough for polling every 250 ms.
- **What a tester with an iX2500 should try**: `lectoscan find --all` (does it list `ScanSnap
  iX2500 (ssNR)`, 164 bytes?), pairing in the app (does the panel ask to allow the computer, does
  "Lectoscan" appear in its list afterwards?), choosing Lectoscan on the panel, a PC scan simplex
  and duplex, 150 and 400 dpi, gray, a scan with the panel's Scan button, an empty feeder and a
  second scan right after the first. The diagnostics file names the model as `ScanSnap iX2500
  (ssNR search, HTTPS API with a pinned key, ...)` and logs each step ("pairing with the ScanSnap
  iX2500: confirm on the scanner's touch panel", "ScanSnap iX2500 paired", "session opened",
  "scan button: the scanner's hardware status is polled"); an error reply shows as "HTTP <status>
  <title>, error code <n>".

### iX1300: supported since 0.1.3, untested on a real device

- Wi-Fi 802.11a/b/g/n/ac, Access Point and Direct Connect modes, powers on when the cover is opened;
  ScanSnap Home [12] (**doc**). It was also supported by ScanSnap Manager over Wi-Fi: one computer per
  scanner, a new computer disconnects the old one [14] (**doc**).
- Best documented `VENS` model: ix1300-wifi's PROTOCOL.md marks every item as hardware-tested or not
  (firmware 0J00) [5] (**code**). Independent implementations: scansnap-vens (Rust, eSCL bridge) [6],
  a panelbeater fork [7], an experimental SANE backend [29], PaperDock [30] (**code**).
- No touch panel, no users or profiles on the scanner. The Scan button sends a UDP notice to the host
  holding the reservation; short and long press differ [5] (**code**).
- Host ID: the scanner keeps one registered host ID (from ScanSnap Home's setup). Clients read it with
  C2 (works without a reservation) or from discovery offset 124 and reserve with it; ScanSnap Home
  re-registers its own ID when it connects [6] (**code**). Registering an own ID over Wi-Fi (`DC` ops 0/3)
  is described but not verified [5].
- Scan details that differ from the iX1600: width 0x2880, pre-read length 0x4350, automatic window
  length 0xA543 (895 mm); multifeed byte 0x88; second paper path (front "return" slot: D4 byte 1 = 6,
  pre-read 0x4410); long-page mode with alternating ("mutual") READs of 0x20000 B up to ~3 m; first READ
  often answers sense 3/80/13 (retry); paper jams show up only as a set exit bit in C2; auto power-off
  via `E6` [5] (**code**).
- Code changes: `VENS` magic and probe, VENS registration with trigger port, UDP notice listener,
  keep-alive every 15 s, model-specific blocks, return slot as a source, always patch the JPEG SOF
  height, skip all of `users.rs`/`pair.rs`.
- **Built (2026-12-20), untested on a real device:** `lectoscan_proto::model::IX1300`
  (`Api::VensNew`), the bytes in `lectoscan_proto::ix1300`, the session in `lectoscan_net::ix1300`,
  the test scanner's iX1300 mode in `lectoscan_net::fake::ix1300` (`FakeModel::Ix1300`,
  `LECTOSCAN_FAKE_MODEL=ix1300`). Every fact names its section of ix1300-wifi's `PROTOCOL.md`
  (commit `22b4592`) or its file in scansnap-vens (commit `8c8c312`). Own code, written from those
  descriptions; the byte values and rules they document are credited in `THIRD_PARTY_NOTICES.md`.
  - Search: the `VENS` probe Lectoscan already sent; the 144-byte reply naming `ScanSnap iX1300` is
    a supported scanner, unless its password flag is set. The session's own search now sends the
    `VENS` probe next to the `ssNR` one.
  - Setup ("Pair with the scanner"): nothing is written to the scanner. Lectoscan reads the host ID
    the scanner has registered with `C2` (bytes 0x20..0x27, works before a reservation) and
    reserves with it, as scansnap-vens does. The setup step checks that such an ID exists and
    that the scanner is free (one reservation, released at once). Without an ID (`FF..FF`, or
    result -6/-7) the app says: set the scanner up once with ScanSnap Home (connect it and finish
    the Wi-Fi setup), quit ScanSnap Home, try again. The user never types or copies the ID.
    Result -4 (another computer, usually ScanSnap Home, holds it) is "busy".
  - Session: `INQUIRY` and `C2` on Port1, the reservation on Port2 (mode 0, 30 s, the trigger port,
    local time and its UTC offset), then a keep-alive round every 15 s (up to three datagrams
    0.5 s apart until the 12-byte answer). The reservation is held while the app runs, since only
    its holder gets the Scan button; closing releases it. Two unanswered keep-alive rounds, the
    notice "forced release" (0x11) or "power off" (0x10) end the session, and the app opens a new
    one when the scanner is back.
  - Scans: `C2` picks the paper path (top chute, front slot, none: no job is started without
    paper), then `D8`, `E9`, `D4`, `C2`, `D5`, per sheet `E0`, the front's READs and pixel size, the
    back's READs and pixel size, and `D6`. Busy is retried, 3/80/13 too (0.1 s), the 2-byte prefix
    of every READ reply must name the page and sequence asked for. The real height from the pixel
    size goes into each JPEG's frame header. Front slot: pre-read 0x4410, `D4` bytes 1 = 06 and
    4 = 00. Colour is the tested automatic colour mode (`C1`); grey is made on the PC as for the
    iX1600. Double feed detection on (`88`) or off (`00`). 150, 200, 300 and 600 dpi (only 300
    tested by ix1300-wifi). Both sides are always read, simplex drops the back; pages are turned
    by 180° (PROTOCOL.md 8.9: upside down).
  - Scan button: the trigger datagram (code 0x01) to the port in the reservation, three copies per
    press counted once (the last 16 sequence numbers per code are kept). A long press (byte 14 bit
    5) scans like a short one. The status' button bits are ignored (they did not change over the
    network, PROTOCOL.md 2.1).
  - **Not supported on the iX1300 yet**: a scanner password (reservation results -2/-3 and the
    password flag of the search reply say so; the encoding of the iX1300's password is not
    documented), page counters (no read documented), the long page mode (mutual READ, up to 3 m;
    pages up to about 895 mm work without it), stopping in the middle of a stack (`D8`, `E0`, `D6`
    feeds the rest out unscanned), "continue scanning" for several front slot sheets in one
    document beyond what the app already does, a separate action for the long press, the jam hint
    from the exit sensor after the last sheet (section 8.5 says the bit can be set without a jam),
    the auto power-off time (`E6`), registering an own host ID over Wi-Fi (`DC`, not verified), TLS.
- **What a tester with an iX1300 should try**: `lectoscan find --all` (does it list `ScanSnap
  iX1300 (VENS, 144-byte reply)`, password set: no?), quit ScanSnap Home, the setup in the app (it
  should say "ready" at once, or ask for the ScanSnap Home setup), a PC scan of two sheets duplex
  and simplex, a scan with the Scan button (short and long press), a sheet in the front slot,
  150 and 600 dpi, grey, a scan with the double feed detection off, a long receipt, an empty
  chute, a second scan right after the first, and leaving the app idle for a few minutes before
  pressing the button. The diagnostics file names the model as `ScanSnap iX1300 (VENS, reserved
  with the host ID ScanSnap Home registered, ...)` and logs "ScanSnap iX1300: checking the
  computer ScanSnap Home registered on the scanner", "session opened: FUJITSU ScanSnap iX1300,
  firmware 0J00" and "scan button: listening for the scanner's notices (UDP)". A refused
  reservation shows as "busy" (-4), "set it up with ScanSnap Home" (-6/-7) or "reservation
  refused: <reason> (<n>)".

### iX500: medium-high

- Wi-Fi 802.11b/g/n, 2.4 GHz, Access Point mode [13] (**doc**). Originally ScanSnap Manager (PC over
  Wi-Fi, set up with a USB cable first, one computer per scanner [15]) and ScanSnap Connect Application
  for phones, which reached the iX500 directly over Wi-Fi from app version 2.0.0 [16] (**doc**). The
  Connect Application was withdrawn in 2025, and ScanSnap Home for mobile does not support the iX500
  [31] (**doc**). ScanSnap Home for PC still supports it [23] (**doc**); scansnack captured ScanSnap Home
  4.1.0 talking to an iX500 over Wi-Fi [2] (**capture**).
- Protocol: `VENS`, 132-byte discovery reply, 96-byte registration carrying the encoded Wi-Fi password
  (`"%03d" % (ord(K[i]) + ord(c) + 11)`, `K = "pFusCANsNapFiPfu"`), no users/profiles, UDP notices for
  button (0x01), lid closed (0x10) and power-on (0x21, port 53220) [2] (**code**). The same encoding and
  frames are described for the mobile Connect Application [18] and in bramheerink/scansnap [17]
  (**capture**, **code**). So the "ScanSnap Connect" protocol and ScanSnap Home's iX500 protocol are the
  same `VENS` dialect.
- Host table: only ScanSnap Home's USB Wi-Fi setup writes it; a client must reuse the host ID that
  discovery shows at offset 124 (`-7` otherwise) [2]. `-4` = in use by another host or over USB [2].
  The scan channel only answers frames carrying the MAC that registered [2] (**code**).
- Scan details: D4 byte 4 multifeed 0xd0; dpi 150/200/300/600; page-size table (auto 0x28d0 x 0x44dc,
  A4, Letter, Legal, B5, A5, B6) in 1/1200 inch; always color; pages rotated 180°; one client at a time
  on 53218 [2] (**code**).
- Code changes: as for the iX1300 plus password handling (derive the default from the serial in the
  discovery name, ask otherwise), C2 length 0x20, 132-byte discovery reply, re-register after the
  power-on notice.
- More sources read on 2026-12-20: AirScap's `protocol.en.md` [18] (MIT) describes the ScanSnap
  Connect Application's frames: the same password encoding (its example `0700` gives
  `171136176174`), a 384-byte registration with reserve mode 1, interface version 4, timeout 5 and
  **no host ID** (zeros at frame offset 108), answered 0 or -3 (**capture**, **code**). Open
  ScanSnap [36] (MIT, `AGENTS.md`) drives an iX500 (firmware 0U00) over Wi-Fi through its own
  SANE backend: the registration expires about 40 s after it was made unless the keep-alive probe
  (seq 1) comes at least every 10 s; `0x12` with the holder's MAC releases it; ScanSnap Home on a
  Mac uses the MAC shifted left by 16 bits (the MAC and two zero bytes) as host ID; the Scan button
  showed as a one-poll pulse in `C2` at 0.2 s polling, while no UDP notice to 55265 was seen there
  (**code**, live). Its USB Wi-Fi set-up writes the host table with the SCSI diagnostic commands
  `CLR HOSTID ADATA` and `REG HOSTID DATA` (USB only, not usable over Wi-Fi).
- **Tested by a user (2026-12-24, issue #6):** firmware 0U00, Docker service 0.3.2, scanner reset to
  factory settings, no ScanSnap Home set-up. Scan button, scans from Home Assistant, both sides,
  page orientation and "paper in feeder" work. After the reset the scanner answered unknown host
  IDs with `-6`, not `-7`, and took the Connect Application's registration without a host ID
  (status 0). With 0.3.3 it paired on its own, and gray (300 dpi, one side) and
  colour at 600 dpi worked too. 150 dpi and `pair` with a changed Wi-Fi password were not tried.
- **Built (2026-12-20):** `lectoscan_proto::model::IX500`
  (`Api::VensOld`), the bytes in `lectoscan_proto::ix500`, sessions in `lectoscan_net::ix500`,
  every fact marked with its source.
  - Search: the session's search sends the `ssNR` and the `VENS` probe together (as for the
    iX1300); a 132-byte reply naming `ScanSnap iX500` is a supported scanner, a 144-byte one is
    the iX1300's newer layout. The app keeps the model seen last in `model.json`, so the next
    start knows it (its password, its setup text) before the scanner answers.
  - Registration `0x11`, 96-byte body as scansnack (interface version from the search, `0x1e`,
    reserve mode 0, password flag, host IP, notice port, encoded password, local time, host ID,
    bias). The password is the one the user entered (kept in the system's credential store),
    else the factory one from the serial in the search reply's device name. Host IDs tried in
    turn while the scanner answers `-7` or `-6`: the one that worked before (kept per serial number in
    `ix500.json` in the app folder), the one the search reply names (the host ScanSnap Home
    registered), the MAC with two zero bytes, Lectoscan's own; then the Connect Application's
    registration without a host ID (it lets a computer in without the USB set-up, issue #6). `-2`/`-3`: the setup asks for the Wi-Fi password
    with the hint "last four digits of the serial number"; `-4`: busy; nothing accepted: the
    setup says to set the scanner up once with ScanSnap Home over USB.
  - Keep-alive: three `VENS` probes (seq 1, flag `0x1000`, the sending port) 0.5 s apart every
    10 s. Release `0x12` (extra field 1) when the session closes.
  - Status: `C2` with 0x20 bytes (feeder byte 3 bit 7, button byte 4 bit 0).
  - Scan: `C2`, `D5 00 00 00 08 08`, `D8`, `E9`, `D4`, `C2`, `03`, then per sheet `E0`, front and
    back READs with the image index (0, 2, 4 ... and one more for the back, the header
    `[index, chunk]` checked), image info with the back's index, `C2`; `D6` on a new connection.
    150, 200, 300, 600 dpi, automatic size, colour (grey made on the PC), double feed detection
    on or off (D4 byte 4), pages turned by 180 degrees, simplex drops the back. Page counters with
    `D9`.
  - Scan button: the UDP notice `0x01` to the registered port (repeats within 3 s counted once)
    and the `C2` byte 4 pulse; power off (`0x10`) or on (`0x21`, port 53220): the session ends and
    the app registers again.
  - **Not supported on the iX500 yet**: fixed paper sizes (Lectoscan crops on the PC), grey or
    black and white made on the scanner, long pages, writing the host table (USB only), the
    battery and power-off settings (`E6`, `EB`), firmware and serial reads (`E7`).
- **What a tester with an iX500 should try**: `lectoscan find --all` (does it list `ScanSnap
  iX500 (VENS)`, 132 bytes?), pairing in the app with ScanSnap Home quit (does it ask for the
  password only when it was changed?), a PC scan simplex and duplex, 150 and 600 dpi, gray, the
  Scan button, an empty feeder, a second scan right after the first, closing and opening the lid
  while Lectoscan runs. The diagnostics file names the model as `ScanSnap iX500 (VENS, older
  layout: ...)` and logs "pairing with the ScanSnap iX500: registration with its Wi-Fi
  password", then how it registered ("registered as ScanSnap Home does, with the host ID the
  scanner names, password from the serial number", or "as the ScanSnap Connect Application
  does (no host ID)") and whether the power-on notice port was free. A refused registration
  shows as "the scanner refuses the Wi-Fi password", "scanner is busy" (-4) or "the scanner
  does not know this computer" (every host ID refused with -7 or -6).

### iX100 and iX110: medium

- iX100: Wi-Fi 802.11b/g/n, 2.4 GHz, Access Point and Direct Connect, battery, single Scan button,
  simplex [19] (**doc**). iX110 (sold in Japan since 2025-11-13) is an iX100 with USB-C, same Wi-Fi
  [20] (**doc**). Both are listed for ScanSnap Home [32] (**doc**). Password prompt, default last 4 digits
  of the serial [14] (**doc**).
- scansnack PR #31 (open, "hardware confirmed working" [28]): `VENS`, discovery like the iX500
  (interface version 6, 132 B), reservation with the encoded password and the paired host ID, scan
  sequence D5, D8, E9, D4, C2, 03, E0, READ, 03, C2, READ info; E9 0x2880 x 0xA543; 300 dpi auto size only
  verified; no reliable end-of-batch signal (client waits ~10 s for the next sheet); cleanup D6 on a fresh
  connection [3] (**code**).
- hgjazhgj/ScanSnap-ix110-driver: Wi-Fi driver for iX100/iX110 with a 128-byte reserve (interface
  version 0x0010, password, "manager ID"), and it requests **uncompressed** color/gray/mono images
  instead of JPEG [21] (**code**, no license). The two projects disagree on details (interface version,
  host key); likely firmware or model differences (**guess**).
- Code changes: as for the iX500, plus simplex only, manual feed loop with a timeout, no duplex READ.
- **derived (2026-12-20):** the iX100's 92-byte "reserve payload" in scansnack's write-up is the
  iX500's 96-byte registration body seen from frame offset 36: its `00 06 1e 00` is the interface
  version and timeout, its "token" `175134176179` the encoded factory password `4505` (the last
  four digits of the serial in its example name), its tail `fffff1f0` the bias of UTC+1. hgjazhgj's
  driver [21] builds the same 128-byte frame and makes up a random host ID, which suggests the
  iX100 keeps no host table.
- **Built (2026-12-20); the iX100 works on a real device (issue #15, 2027-01-01):** `IX100` and `IX110` (the iX110 by guess
  exactly like the iX100) in `lectoscan_proto::model`, sharing the iX500's code with these
  differences: only 300 dpi (other resolutions become 300), the captured `E9`/`D4` blocks sent
  byte for byte, simplex, the scan `D5`, `D8`, `E9`, `D4`, `C2`, `03`, then per sheet `E0`, READ
  (index 0, the JPEG found between its markers), `C2`, image info (`28 00 80 00 00 00 ...`, dpi
  at 18/20), `C2`; after each sheet up to 30 s (AirScan: 10 s) for the next one in the feed slot (`C2` byte 3
  bit 7 clears), then the release `C2`, `D8`, `D6` on a new connection. Pages are turned by 180
  degrees as scansnack's iX100 code does by default (not stated in its write-up).
  **Not supported on the iX100 yet**: other resolutions than 300 dpi, fixed sizes, the page
  counters, the battery state.
- **Ending a job in the middle of a stack** (own test, iX1600, 2027-01-01): `D6` after sheet 2 of 5 does not stop
  the feeder, with or without `F1`; the other three went through, their pages lost. `F1 04` (cancel in the SANE
  driver) in the middle of a job hung the scanner until it was switched off: never send it over Wi-Fi.
- **The Scan button while a job runs** shows only as a pulse in `C2` byte 4 bit 0, no notice is sent; between
  two sheets it finishes the scan, in the middle of a sheet the scanner stops with sense `3/80/20` [28].
- **What a tester with an iX100 or iX110 should try**: as for the iX500, plus several sheets fed
  one after the other (within 30 s each), whether the pages come upright, and the Scan button
  while no sheet is in the slot.

### iX1400 and iX2400: none over the network

USB only, no touch panel [11] (**doc**). panelbeater says the iX1400 "shares the platform" with the iX1500
[4], but that only matters for USB. scansnap-gui lists the iX1400 as a Wi-Fi target [33]; this is wrong
per the vendor spec.

### S1300i, S1100i, SV600: none

USB only [22][24] (**doc**). ScanSnap Connect Application could receive images from these only through a
computer running ScanSnap Manager, not from the scanner [16] (**doc**), so there is no scanner protocol
to implement.

### Network-only and business models: out of scope

- ScanSnap N1800 (Ethernet, standalone network scanner) is listed in scansnack's model table as "not
  examined" [22]. No public work found.
- fi-7300NX (Wi-Fi + Ethernet, 4.3" panel) and the fi-8000 / SP-11xxN Ethernet models work with
  PaperStream IP or PaperStream NX Manager [25] (**doc**). Nothing suggests they speak the ScanSnap
  `ssNR`/`VENS` protocol, and no reverse-engineering was found [26]. Ricoh ships its own Linux SANE
  driver for the fi series [26] (**doc**).

### ScanSnap Cloud and the "Ricoh" models

- ScanSnap Cloud lets iX1600, iX1500, iX1300, iX100 and iX500 upload directly to the vendor's cloud;
  2025/2026 firmware updates were required for a server security change [34] (**doc**). This is HTTPS to
  PFU servers, not a LAN protocol: nothing for Lectoscan to talk to. A scanner set up only for the cloud
  still answers the PC protocol (panelbeater #21 [4]).
- "Ricoh-branded successors" are the iX2500 and iX2400 (PFU is a Ricoh company); iX110 is the newest
  iX100. Of these only the iX2500 and iX110 have Wi-Fi.

## What Lectoscan's code would need

A model capability table (`Model` → dialect, duplex yes/no, dpi list, page sizes, panel yes/no, sources)
is the centre of it. Places to change:

| Area | File | Change |
| --- | --- | --- |
| Magic | `lectoscan-proto/src/frame.rs` | `MAGIC` is a constant `ssNR`; make it a `Dialect` (`Ssnr`, `Vens`, later `V2ss`) for client frames and `FrameReader` |
| Discovery | `lectoscan-proto/src/probe.rs`, `lectoscan-net/src/find.rs` | done 2026-12-14: all three probes, both `VENS` reply layouts parsed (model, ports, password flag, interface version); still open: registered host ID (124) for the `VENS` registration |
| Registration | `lectoscan-proto/src/control.rs` | VENS 0x11 body (96 B: trigger port, encoded password, time, host ID, UTC offset); negative statuses −1..−9 [5] |
| Identity | `lectoscan-net/src/identity.rs`, `pair.rs`, `lectoscan-proto/src/users.rs` | no user list on VENS models: adopt the host ID the scanner already has (discovery 124 or C2 0x20); keep our own identity only for `ssNR`; hide `pair` |
| Button | `lectoscan-net/src/watch.rs` | UDP listener on the trigger port (48-byte notices, three copies, de-duplicate by sequence) for iX1300/iX500 and the iX1500 panel datagram; power-on notice on 53220 → register again |
| Keep-alive | `lectoscan-net/src/session.rs` | probe with seq 1 every 15 s (iX1300 drops the reservation otherwise) |
| Status | `lectoscan-proto/src/status.rs` | C2 length 0x20 or 0x30; bit meanings per model (iX1300: feed sensor byte 2, long press byte 4 bit 5) |
| Scan blocks | `lectoscan-proto/src/mode.rs`, `scsi.rs` | per-model E9/D4 (widths 0x28d0 / 0x2880, heights, multifeed byte), page sizes, `F1` only on iX1600, return slot (iX1300), long-page mutual READ, retry on 3/80/13, sense texts (3/80/07 double feed, 3/80/20 iX100 abort) |
| Images | `lectoscan-proto/src/image.rs` | patch SOF height always (iX1300 pads every page), rotate 180° where the model needs it, simplex models without back side |
| Tests | `lectoscan-net/src/fake.rs` | fake scanner per dialect, driven by the byte tables of each write-up |
| Tools | `lectoscan-proto/src/frame.rs`, `tools/lectoscan-cli/src/capture/`, `tools/capture/capture.ps1` | `lectoscan capture analyse` and `redact` already read `ssNR`, `VENS` and `V2ss` frames; `capture.ps1` defaults to the address in `captures/scanner.json`, which `lectoscan find` writes only for supported (`ssNR`) scanners, so owners of other models pass `-Scanner <ip>` |

## What an owner would need to do

Cheapest first:

1. **Probe only** (no capture, no ScanSnap Home): `lectoscan find --all` sends the three discovery
   tags and prints every answer (model, ports, dialect) with a redacted hex dump, and where to report
   it. This alone tells us the iX2500's dialect.
2. **Capture of ScanSnap Home** with `tools/capture/capture.ps1 -Scanner <scanner-ip> -Name <model>-<what>`
   (Windows, admin, pktmon; on a Mac: Wireshark or `tcpdump host <scanner-ip>`). ScanSnap Home must be
   quit before the capture starts, then started inside it. One capture per step:
   - start of ScanSnap Home until the scanner shows as connected (discovery, registration, user calls)
   - one PC-started scan with the default profile (color, auto, duplex where possible)
   - the same with 150 and 600 dpi, gray, black and white, simplex, a fixed page size (A4), multifeed
     detection off
   - a scan started with the scanner's Scan button (and long press on the iX1300)
   - model specials: return slot and a long receipt (iX1300), several manually fed sheets (iX100),
     a paper jam and an empty feeder
   - power off and on while ScanSnap Home runs (notices, re-registration)
   - panel models: add the computer, save a profile, switch the user on the panel
3. **Firmware and versions**: model, firmware (ScanSnap Home shows it), ScanSnap Home version, Wi-Fi mode
   (Access Point or Direct).
4. **Live test** of a branch build against their scanner, after 2.

Privacy: captures contain the scanned pages, serial number, MAC addresses and the host ID. Owners should
scan a blank or test sheet, and either attach only the copy that `lectoscan capture redact` writes to a
public issue, or send the original privately (scansnack asks for private captures too [22]).

## Licenses of the sources

| Project | License | Use for Lectoscan (MIT OR Apache-2.0) |
| --- | --- | --- |
| elte0/scansnack [1][2][3] | MIT | facts from the write-ups; iX1500, iX500 and iX100 byte templates and sequences adapted from its code, credited in `THIRD_PARTY_NOTICES.md` |
| zer0pwned/ix1300-wifi [5] | MIT (LICENSE file; GitHub shows "other") | facts from PROTOCOL.md |
| P4suta/scansnap-vens [6] | MIT OR Apache-2.0 | facts |
| mzyy94/AirScap [18] | MIT | facts; the Connect Application's registration, credited in `THIRD_PARTY_NOTICES.md` |
| thomergil/open-scansnap [36] | MIT | facts |
| appositeit/panelbeater [4], amarjandu fork [7] | GPL-2.0 | facts from docs and issues only, no code |
| bramheerink/scansnap [17] | GPL-2.0 | facts only, no code |
| hgjazhgj/ScanSnap-ix110-driver [21] | no license | facts only, no code |
| mxovd/sane-backends-scansnap [29] | SANE (GPL) | facts only, no code |
| thecodinglab/snapctl [35] | MIT | facts from `docs/protocol.md`; scan task, profile archive and the pinned TLS verifier adapted from its code, credited in `THIRD_PARTY_NOTICES.md` |

## References

Open-source projects (all read 2026-12-13):

1. scansnack, iX1500 protocol: https://github.com/elte0/scansnack/blob/main/docs/protocol-ix1500.md
   and overview https://github.com/elte0/scansnack/blob/main/docs/protocol.md
2. scansnack, iX500 protocol: https://github.com/elte0/scansnack/blob/main/docs/protocol-ix500.md
3. scansnack, iX100 protocol (PR #31, not merged):
   https://github.com/elte0/scansnack/blob/63fb9530ef56404585c05382b6f99595ba160a37/docs/protocol-ix100.md
   and https://github.com/elte0/scansnack/pull/31
4. panelbeater (iX1500), protocol and issues: https://github.com/appositeit/panelbeater/blob/main/docs/PROTOCOL.md,
   iX1600 report https://github.com/appositeit/panelbeater/issues/23, cloud-only setup
   https://github.com/appositeit/panelbeater/issues/21, missing `conn_user`
   https://github.com/appositeit/panelbeater/issues/24
5. ix1300-wifi, PROTOCOL.md: https://github.com/zer0pwned/ix1300-wifi/blob/main/PROTOCOL.md
6. scansnap-vens (iX1300 eSCL bridge), host ID decision:
   https://github.com/P4suta/scansnap-vens/blob/main/docs/adr/reuse-the-registered-host-identifier.md
7. panelbeater fork with iX1300 support: https://github.com/amarjandu/panelbeater (announced in
   https://github.com/appositeit/panelbeater/issues/1)
17. bramheerink/scansnap (iX500, Linux): https://github.com/bramheerink/scansnap/blob/main/PROTOCOL
18. AirScap (iX500, ScanSnap Connect Application protocol): https://github.com/mzyy94/AirScap/blob/master/protocol.en.md
21. ScanSnap iX100/iX110 driver (USB and Wi-Fi): https://github.com/hgjazhgj/ScanSnap-ix110-driver
    (`wifi/src/driver.py`)
22. scansnack model list: https://github.com/elte0/scansnack/blob/main/docs/models.md
27. SANE backend descriptions: https://gitlab.com/sane-project/backends/-/blob/master/doc/descriptions/fujitsu.desc,
    https://gitlab.com/sane-project/backends/-/blob/master/doc/descriptions/epjitsu.desc
28. scansnack issue #30 (iX100) and PR #34: https://github.com/elte0/scansnack/issues/30,
    https://github.com/elte0/scansnack/pull/34
29. SANE backend for the iX1300 over Wi-Fi: https://github.com/mxovd/sane-backends-scansnap/blob/master/SCANSNAP_BACKEND.md
30. PaperDock (iX1300 USB + experimental Wi-Fi): https://github.com/designshot/paperdock
33. scansnap-gui: https://github.com/jerosch/scansnap-gui
35. snapctl, the iX2500 over Wi-Fi from Linux, with its protocol description:
    https://github.com/thecodinglab/snapctl (`docs/protocol.md`, commit `5153f31`)
36. Open ScanSnap (iX500 over Wi-Fi and USB on a Mac, MIT): https://github.com/thomergil/open-scansnap
    (`AGENTS.md`, "Wi-Fi scan protocol" and "USB Wi-Fi setup", read 2026-12-20)

Vendor (PFU/Ricoh):

8. iX1600 product page: https://www.pfu.ricoh.com/global/scanners/scansnap/ix1600/
9. iX1500 product page: https://www.pfu.ricoh.com/global/scanners/scansnap/ix1500/
10. iX2500 product page: https://www.pfu.ricoh.com/global/scanners/scansnap/ix2500/, US launch
    2025-06-24 https://www.businesswire.com/news/home/20250624240810/en/PFU-America-Inc.-Unveils-ScanSnap-iX2500
    and Direct Connect update https://www.pfu.ricoh.com/global/scanners/topics/news20251015-1/
11. Differences iX2500 / iX2400 / iX1600 / iX1400:
    https://scansnap-faq.pfu.ricoh.com/hc/en-us/articles/21619450199321-What-are-the-differences-among-ScanSnap-iX2500-iX2400-iX1600-and-iX1400
    - 11b. Changing users on the touch panel (iX2500, iX1600, iX1500):
      https://www.pfu.ricoh.com/imaging/downloads/manual/scansnap_help/en/pc/topic/ope_profile_change_user.html
12. iX1300 product page: https://www.pfu.ricoh.com/global/scanners/scansnap/ix1300/
13. iX500 product page: https://www.pfu.ricoh.com/global/scanners/scansnap/ix500/index.html
14. ScanSnap Manager manual, connecting iX1300/iX100 to a computer:
    https://www.pfu.ricoh.com/imaging/downloads/manual/basic/win/en/topics/wf_apc_pc_100.html
15. ScanSnap Manager manual, connecting iX500 to a computer:
    https://www.pfu.ricoh.com/imaging/downloads/manual/basic/win/en/topics/wf_apc_pc.html
16. ScanSnap Connect Application requirements (archived):
    https://www.pfu.ricoh.com/global/scanners/scansnap/features/ssca-requirement.html
19. iX100 product page: https://www.pfu.ricoh.com/global/scanners/scansnap/ix100/
20. iX110 product page (Japanese): https://www.pfu.ricoh.com/scansnap/products/ix110/ and press release
    https://www.pfu.ricoh.com/news/2025/news251030.html
23. ScanSnap Home, discontinued models (Windows):
    https://scansnap-faq.pfu.ricoh.com/hc/en-us/articles/20358805131417-Windows-Discontinued-Models and
    supported earlier models
    https://scansnap-faq.pfu.ricoh.com/hc/en-us/articles/14896951997849-Does-ScanSnap-Home-support-earlier-ScanSnap-models
24. SV600 product page: https://www.pfu.ricoh.com/global/scanners/scansnap/sv600/
25. fi-7300NX: https://www.pfu.ricoh.com/global/scanners/fi/fi7300nx/; PaperStream NX Manager:
    https://www.pfu-us.ricoh.com/scanners/software/paperstream-nx-manager
26. Ricoh multi-OS drivers for the fi series: https://www.pfu.ricoh.com/global/scanners/fi/multios-driver/
31. End of ScanSnap Connect Application:
    https://scansnap-faq.pfu.ricoh.com/hc/en-us/articles/42136433229593-Notice-of-end-of-provision-and-support-for-ScanSnap-Connect-Application-for-iOS-Android
32. ScanSnap Home requirements (Japanese, lists iX110):
    https://www.pfu.ricoh.com/scansnap/software/sshome/requirement.html
34. ScanSnap Cloud firmware notices and ScanSnap Manager end (2024-11-07):
    https://www.pfu.ricoh.com/global/scanners/scansnap/news/info.html
