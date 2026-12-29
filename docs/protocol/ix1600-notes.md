# ScanSnap iX1600 Wi-Fi: capture notes

Working notes from Phase 0. Source: captures of ScanSnap Home 4.1.0.5 talking to an iX1600 over Wi-Fi
(2026-12-01 and 2026-12-12), analysed with what is now `lectoscan capture analyse`. Raw captures, images and
identifiers are not in the repository. Framing, ports and the SCSI tunnel follow the iX1500 write-up
of scansnack (MIT, `docs/protocol-ix1500.md`); this file lists what was observed on the iX1600 and
where it differs.

Status: the sections up to "Open" describe ScanSnap Home's traffic; "Result of Phase 0" is our own client.

## Same as iX1500

- Discovery on UDP 52217 with tag `ssNR`; 144-byte reply with model `ScanSnap iX1600`, scan port
  53218, control port 53219. `VENS` and `V2ss` probes are sent by ScanSnap Home too (see
  "Discovery with all three probes" below).
- Heartbeat: `ssNR` seq 1 from the host, 12-byte replies `ssNR 8001 0000 …`.
- No TLS, no encryption anywhere.
- Control channel: one TCP connection per command, 16-byte greeting first.
- Registration `0x11`: 352-byte body, starts `01 00 1e 00`, flag 0 (connect), host port 55265 at
  offset 18, host ID at offset 76. Reply status `01000000`.
- `0x13` device name (reply 112 B), `0x30` state (reply 32 B), `0x12` (no body).
- Scan channel initialisation: `12` INQUIRY (0x60), `E7` (0x0C), `12 01 f0` (0x8B on the iX1600,
  0x90 on the iX1500).
- Pages arrive as complete JPEGs, 2608 px wide at 300 dpi, both sides always read.
- READ chunks carry a 2-byte prefix (side, chunk) before the JPEG data.

## Control calls seen (`0x41`)

| Sub | When | Request JSON keys | Reply |
|---|---|---|---|
| 0x0410 | app start, before registration | current_user_id, function_level, host_address, host_port, version | ack |
| 0x0210 | after registration | same keys as 0x0410 | ack |
| 0x0100 | after 0x0210 | none | users (`conn_user`) and profiles, ~3.5 KB |
| 0x0610 | PC-started scan only, right before `D5` | version, prof_id | ack |
| 0x0200 | right after the panel's button request (C2), before the scan | none | the profile selected on the panel, ~0.8 KB |

The iX1500 write-up has no 0x0410 and no 0x0200.

## Scan sequence (color, 300 dpi, duplex; identical for PC and button)

```
[PC only] 0x41/0x0610 select profile on the control channel
D5 00 00 01 08 08        out 8 B zeros, in 8 B
F1 0F 01 00 …            new on the iX1600, no data either way
D8                       start
E9 …20                   out 32 B, see below
D4 …50                   out 80 B, see below
D5 00 00 00 08 08        second D5, out 8 B zeros, in 8 B
E0                       feed sheet
28 00 00 02 00 00 30 00 00 00 00 00   front JPEG, status 2 = CHECK CONDITION at page end
03 (REQUEST SENSE)       0/00/00 with EOM bit
28 00 80 00 00 00 00 00 20 …          image info 32 B
28 00 00 02 00 80 30 00 00 00 01 00   back JPEG
03                       0/00/00 EOM
28 00 80 00 00 80 00 00 20 …          image info back
E0                       next sheet: CHECK CONDITION
03                       3/80/03 = feeder empty, end of batch
D6                       release, about 2 s later
```

ScanSnap Home opens a new scan-channel connection after each batch.

E9 block (300 dpi): `012c012c 000028d0 000045a4 05` then 19 zero bytes
(x/y dpi 300, width 0x28D0 and height 0x45A4 in 1/1200 inch; iX1500 used height 0x44DC).

D4 block (color 300): `00030101d000c1808080908080008001 000000000000000000000000000000 300010012c012c0582 00000000 28d0 0000 45a4` then zeros up to 80 B.

Image info (32 B): width 0x0A30, max height 0x1168, width 0x0A30, height 0x0340/0x0341, dpi 300/300.

## Status (`C2`) and the scan button

- Polled about every 250 ms while the scan channel is open; not polled during a scan.
- Data byte 3 bit 7: feeder empty (`80` = empty, `00` = paper inserted).
- Data byte 4 bit 0: short pulse when the panel's Scan button is pressed.
- Data byte 14 bit 5 (`0x20`): the panel's scan request. It **stays set** until the host runs a scan
  (D5 … D6); then it drops to `0x00`. ScanSnap Home showed `0x40` briefly after its scan. A host
  must react to this bit, not only to the pulse: a missed pulse leaves the panel on "Es wird auf
  eine Antwort vom Gerät gewartet" for every later press.
- Byte 21: `0x19` under ScanSnap Home when idle, `0x18` with our client and right after a scan;
  meaning unknown, not needed for the button.
- The scanner tells by UDP too, as the iX1500: a 48-byte `ssNR` datagram, three times each, with a code
  as u32 at 8. Code 1 comes to the registered host port when Scan is pressed (seen 2026-12-21). Codes
  0x11 (to the host port), 0x23 and 0x30 (to every computer, port 53220) came within 4 s before ScanSnap
  Home connected (2026-12-19); their meaning is open. The recordings of 2026-12-12 have none.
- The display goes off by itself. The heartbeat leaves it off; a status poll (`C2`) switches it on again.
- Byte 16: `e0` while connected.

## Result of Phase 0 (2026-12-12, own throwaway client)

Our client replays ScanSnap Home's control requests (borrowed host ID, nothing new created on the
scanner) and drives the scan channel itself. ScanSnap Home was quit.

| Check | Result |
|---|---|
| Registration `0x11` flag 0 with the borrowed host ID | accepted, `01000000` |
| PC-started scan (0x0610, D5, F1, D8, E9, D4, D5, E0, READ, D6), color 300 dpi duplex | **works**: front and back JPEG, 2608 x 832, decode fine |
| Feeder empty | `E0` gives 3/80/03 on the first sheet; reported, session closed with D6 |
| Abort before feeding | D6 sent; the next run is accepted at once |
| Scan button on the panel | **works** (19:42): request seen in C2 byte 14, scan without 0x0610, both sides |

Scan button: the first four presses seemed lost. Cause: the first press set the request bit
(C2 byte 14 = `0x20`) while our client only watched the short pulse in byte 4. The request stayed
pending, so the panel waited "auf eine Antwort vom Gerät" and ignored further presses. Running a
scan without 0x0610 cleared it; the client now reacts to byte 14 and a fresh press scanned at once.
Also learnt on the way: ScanSnap Home's heartbeat and discovery use flag 0x0100 and port field
0x00ff (the iX1500 write-up says 0x1000); the client now sends them byte-identical.

Discovery: after a session ends, or after a client was killed, the scanner ignores discovery for
more than 90 s; the control channel still answers, so discovery must not be required.
Linux check 2026-12-13 (Raspberry Pi, CLI): still silent 100 s after a session, answered after 5 quiet
minutes; status and scan from Linux work at once with the known address.

## Discovery with all three probes (2026-12-14)

What ScanSnap Home sends, from our two captures of its start (2026-12-12): a `VENS` probe (flag
`0x0010`) and right after it, in the same millisecond, an `ssNR` probe (flag `0x0100`), both seq 0,
port field `0x00ff`, unicast to the scanner's known address; the iX1600 answered only `ssNR`, about
50 to 290 ms later. No `V2ss` probe is in these two captures. The scansnack iX1500 write-up saw all
three tags (`V2ss` flag `0x1000`) sent three times, 0.3 s apart, at ScanSnap Home's start, without
saying the order within a round.

What Lectoscan sends since then (search in the app and `lectoscan find`): per round `VENS`, `ssNR`,
`V2ss` (same 32-byte layout, only tag and flag differ, everything else byte-identical to ScanSnap
Home's `ssNR` probe), to every broadcast address (or to `--ip` / the test scanner), three rounds
0.3 s apart, then it listens until the search time (2 s) is over.

What is parsed (`lectoscan_proto::probe::parse_discovery_reply`): the tag, then

| Reply | Read | Source |
| --- | --- | --- |
| `ssNR`, 120+ bytes | product name 104, scan port 20, control port 24 | ours (iX1600), scansnack (iX1500) |
| `VENS`, 144+ bytes | as `ssNR`, plus password flag 12 (non-zero = set) | ix1300-wifi (iX1300), not seen by us |
| `VENS`, 132 bytes | as `ssNR`, plus interface version 8 (u16) | scansnack (iX500, iX100), not seen by us |
| `V2ss`, 120+ bytes | read like `ssNR` | **guess**: no `V2ss` reply has been seen anywhere |
| anything else | kept as "unknown ScanSnap" with its raw tag and bytes | – |

One scanner answering several probes is listed once, with its most useful reply (`ssNR` ScanSnap
first). Lectoscan connects only to `ssNR` scanners whose product name starts with `ScanSnap`, as
before; the others are listed as "not supported yet" (settings, `lectoscan find`).
`lectoscan find --all` prints every reply with a hex dump in which addresses, MAC, host ID and texts
such as serial numbers and device names are replaced (same rules as `lectoscan capture redact`).

Tested on the iX1600 (2026-12-14): it answers only `ssNR` (one 144-byte reply, as before) and
ignores `VENS` and `V2ss`. The quiet time after a session is unchanged: no reply for about 90 s after
the host closed its session (searches every 15 s from 2 s to 77 s got nothing, at 92 s it answered).
The app connected again as usual afterwards.

## Pairing as our own user (2026-12-12): works

Learnt from a capture of ScanSnap Home saving a profile and from failed attempts:

- **JSON call length fields:** both the BE field at body offset 0 and the LE field at 16 are
  **JSON length + 16** (16 without JSON). Every 0x41 frame of ScanSnap Home follows this. With the
  plain JSON length the scanner reads 16 bytes too little; small calls happened to pass, 0x0110 failed.
- **Short replies:** some replies are 20 bytes, `00000014 ssNR <error u32> <status u32> 0`. The error
  code is at bytes 8..12, e.g. `ffffffff` (0x0110 rejected), `fffffffe` (0x0610 in the wrong state),
  `fffffff9` (0x11: this host is not selected on the panel). A 0x11 reply can carry `01000000` at
  12..16 **and** an error at 8..12, so both must be checked.
- **Pairing sequence (as ScanSnap Home):** 0x12 → 0x11 flag 5 (C2 byte 16 = `e1`, panel shows
  "Wird verarbeitet", no confirmation) → 0x0100 → 0x0110 (users + profiles, compact JSON, key order
  `conn_user{select, users}`, `profiles`, `version`) → 0x0100 → 0x12 → 0x11 flag 0. Pairing is always
  finished, also after errors.
- **Users:** our entry is appended to the user list; `select` must stay unchanged (only the panel
  changes it). The user then picks "Lectoscan" on the panel (tap the user name at the top).
- **Profiles are stored per selected user.** A profile written while another user is selected lands
  in that user's list. After switching to Lectoscan the list was empty (panel showed no profiles and
  "Das Gerät antwortet nicht" on Scan); writing our profile again with Lectoscan selected fixed it.
- **Result:** PC-started scan and panel-button scan both work with our own host ID, user ID and
  profile, ScanSnap Home quit.
- 0x0810 (seen from ScanSnap Home while a profile is edited) sends one profile's scan settings
  (`req_mode` 2); not needed for scanning.

## Scan settings and robustness (live, 2026-12-12, Rust client)

- **Resolution works** at 150, 300 and 600 dpi: dpi in E9 bytes 0..4 and D4 bytes 34..38, rest of
  both blocks as in the color/300 capture. Results: 1296 x 416, 2608 x 832, 5216 x 1616 px for a
  business card.
- **At 600 dpi the JPEG frame header (SOF0) carries the maximum page height** (8912) instead of the
  real one; the real height comes in the image info (READ `28 00 80 …`). Viewers show a gray area
  below the page unless the SOF height is patched; Lectoscan writes the image-info height into it.
- **Gray: clearing D4 byte 14 still gives a color image** (blue ink stayed blue). Gray is therefore
  not sent to the scanner; Lectoscan converts the colour JPEG on the PC into an 8-bit grey JPEG.
- **Reads alternate between sides chunk by chunk** (front 0, back 0, front 1, …), as on the iX1500;
  a side's image info is read right after its end-of-medium sense.
- **Killed client mid-scan:** the next scan works normally; the scanner does not stay stuck.
- **Panel selection decides who may connect:** with Lectoscan selected, ScanSnap Home gets no
  session; with another user selected, Lectoscan's registration returns `fffffff9`.
- Discovery by broadcast finds the scanner in about 2.5 s when no other host holds a session.
- **Stop on the panel** while a sheet is fed: sense 3/80/20 (seen once; SANE's `fujitsu` backend
  calls it "Stop button").
- **Cover open** (opened during a scan to free a sheet): sense 3/80/02; the sheets before it are
  complete, the one in the feeder ends where it was
- **Paper jam** (sheet held while feeding): `E0` → CHECK CONDITION, sense 3/80/01; after D6 the
  scanner answers again at once. A crumpled sheet and two stacked sheets were fed without error
  (the scanner separated the two); no double-feed sense could be provoked.

## Double feed (2026-12-19 from sources; an overlap seen on the iX1600 2026-12-21)

The live test above could not provoke one (the scanner separated two stacked sheets). What
Lectoscan does, and where each value comes from (the iX1600's own way is in the next section):

| What | Value | Source |
|---|---|---|
| Switch | D4 byte 4: `0xD0` ultrasonic detection, `0` off | scansnack `docs/protocol-ix500.md` (MIT), "Scan parameters", from ScanSnap Home's iX500 code |
| Default | `0xD0` | ScanSnap Home's iX1600 D4 above (its default is "Multifeed detection: ultrasonic") |
| Sense | 3/80/07 "double feed" | SANE `fujitsu` backend, `sense_handler` (medium error, ASC 0x80, ASCQ 0x07); panelbeater `docs/PROTOCOL.md` for the iX1500 |
| Status | C2 byte 6 bit 0 "double feed", byte 7 error code | SANE `fujitsu-scsi.h`, get hardware status (`get_GHS_double_feed`, `get_GHS_error_code`); bytes 3 and 4 of that layout match what we saw (feeder, button) |

For comparison, SANE switches detection with MODE SELECT page `0x38` (byte 2: bit 7 enable, bit 6
continue, bit 5 skew, bit 4 thickness = ultrasonic, bit 3 length, bits 0..1 length difference);
read with that layout, `0xD0` would be enable, continue and thickness. The iX1300 write-up
(ix1300-wifi, see `docs/scanners-scansnap-wifi.md`) has `0x88` there, which would read enable and
length. Whether D4 byte 4 really follows that layout is not known: Lectoscan sends only `0xD0` or
`0`.

- **On (profile option "Detect double feeds", the default):** D4 exactly as ScanSnap Home sends
  it. A refused `E0` or a refused `READ` (status 2, with or without data) is followed by REQUEST
  SENSE; 3/80/07 ends the scan like a jam: the complete sheets before stay, the sheet being read is
  dropped, `D6` releases the job. The app says that two sheets were pulled in at once, that the
  pages so far are kept and to put the sheets back. After any scanner error the app logs one C2
  poll: "double feed bit", "error code".
- **iX1500:** the sense handling is the same; its D4 stays as scansnack's template builds it
  (byte 4 `0xD0`, detection on) whatever the profile says, as scansnack names that byte only for
  the iX500.
- **Off:** D4 byte 4 = `0`, all other bytes unchanged. Not tried on the iX1600: if the scanner
  refuses this D4, the scan fails at once with the sense in the log.
- **To try on the device:** two sheets stuck together with a little glue stick along the leading
  edge (the edge that goes in first), fed as the second sheet of a three-sheet stack. Expected with
  detection on: the first sheet's pages, the message, in the log `scan stopped after 2 pages:
  double feed: two sheets were pulled in at once (sense 3/80/07)` and `scanner status after sense
  3/80/07: double feed bit …, error code …`. With detection off the glued pair should go through
  as one sheet. Another sense than 3/80/07 or no error at all goes into this table.

### Overlap on the iX1600 (2026-12-21, seen on the device)

A sheet with a sticky note on it, scanned once by Lectoscan 0.2.0 (detection on: no error, no
message on the panel) and then by ScanSnap Home, which said "Überlappendes Dokument wurde erkannt"
after the sheet (1 page, 1 sheet, offering to continue or finish). ScanSnap Home's traffic, read
with `lectoscan capture analyse`:

- **No error in the SCSI replies.** `E0` status 0, both READs end with status 2 and REQUEST SENSE
  0/00/00 with byte 2 `0x60` (EOM and ILI) and the information field (bytes 3..7) holding what the
  READ fell short by, as for any page (the same in the captures of normal scans). The image info
  blocks have the usual layout.
- **The status says it.** After the back's sense ScanSnap Home polls `C2` with 0x20 bytes (it does
  this after every sheet). Data byte 6 is `0x01` (bit 0, the double feed bit of SANE's layout) and
  byte 7 `0x55` (error code); in all other captures both are 0.
- **ScanSnap Home's answer:** instead of the next `E0` it sends `EE 00 00 00 08 00` with 8 bytes out,
  `00 00 00 55 00 00 00 00` (the error code at byte 3), then `D8`, waits for the user, and releases
  with `D6`. Meaning of `EE` beyond that: not known.
- **The flag is sticky.** Bytes 6..7 already read `01 55` in every poll before ScanSnap Home's scan
  (so probably left from Lectoscan's scan of the same sheet), still after `EE`, `D8` and `D6`, and on
  the next scan connection. What clears it is not known; ScanSnap Home looks at it only after a
  sheet.
- **E9, D4 and F1** were byte-identical to what Lectoscan sends at 300 dpi (D4 byte 4 `0xD0`), so
  the detection works with Lectoscan's blocks; nothing to change there.

What Lectoscan does since 0.2.1 (iX1600, detection on): after each sheet one `C2` with 0x20 bytes;
with byte 6 bit 0 set it sends the same `EE` (error code from byte 7 at out byte 3), stops feeding
and releases with `D6`. All pages so far stay, the last sheet's too, and the app shows the double
feed warning with the error code. With detection off no `C2` is sent between sheets. The test
scanner plays this (`overlap_after`): bit and code from the overlapping sheet's feed until the next
feed, kept over `D6`.

Still to check on the device: a normal sheet right after an overlap warning must scan without one
(if the sticky flag were not cleared by then, every scan would warn); a real double feed (two
sheets glued along the leading edge) may still come as sense 3/80/07, or as this status.

## Several Lectoscan profiles on the panel (2026-12-13, verified on the device)

From a ScanSnap Home capture (read with `lectoscan capture analyse`) and built into the protocol
crates and the CLI (`lectoscan panel write`, `lectoscan panel current`); the fake scanner follows
this, the iX1600 has not been asked yet.

- **Panel Scan button under ScanSnap Home:** C2 shows the button request (data bytes 3..4 `0001` in
  that capture), the host calls `0x41` sub **0x0200** at once (no request body), then scans with
  the settings of the profile in the reply.
- **0x0200 reply:** JSON `{"profiles":[ … ], "version": …}` holding the profile **selected on the
  panel**, with `prof_id`, `prof_name`, `user_id`, `scan_info` (`resolution`, `color_mode`,
  `paper_handling`, …) like an entry of the 0x0100 list. Lectoscan reads the first entry; an empty
  list means no profile.
- **0x0610** (`{"prof_id", "version"}`) comes before a PC-started scan only; noted, not needed for
  the button.
- **Several profiles of one user:** profiles live in the user list per user, so Lectoscan writes all
  its profiles with its own `user_id`, appended after the other profiles' `disp_order`, with the
  same pairing-state write as pairing (backup, 0x11 flag 5, 0x0110, always finished). Profiles that
  are not Lectoscan's stay unchanged and in place; Lectoscan's old profiles that are not in the new
  set are removed. Written only while Lectoscan is the user selected on the panel.
- **Profile IDs:** the first (default) profile keeps the identity's `prof_id`, which PC scans
  select with 0x0610. Every other profile gets 32 hex digits: the identity's first 16 followed by
  a fixed hash (FNV-1a 64) of the app profile's id, so the ID survives renaming and reordering and
  a profile is recognised as Lectoscan's by its prefix. A profile with Lectoscan's `user_id` but
  another ID, or one of these IDs owned by someone else, makes the write refuse.
- **Scan settings in a profile:** `resolution` `normal` 150, `fine` 200, `superfine` 300,
  `excellent` 600 dpi; `color_mode` `color` or `gray`; `paper_handling` `both` or `single`. The
  rest of the profile comes from Lectoscan's existing profile with that ID, else from another
  profile on the scanner, else from a built-in template (as pairing does). `icon_id` is the app
  profile's own icon (`panel_icon`, 1 to 30, default 7 = document); `color_id` stays 2 (the value
  Lectoscan's single profile already used).
- **Icons:** `icon_id` is the same number as `ProfileIcon` in ScanSnap Home's `PfuSsHome.xml`
  (checked on five profiles: 7 document, 2 business card, 12 photo, 24 receipt, 15 magazine).
  `color_id` was 1 for all ScanSnap Home profiles, so it is not a colour chosen per profile.
  The icon pictures are PFU's: Lectoscan names the numbers but never ships the images.
- **Verified on the iX1600 (2026-12-13):** five Lectoscan profiles written with `lectoscan panel
  write` appear on the panel in the written order (`disp_order`); other users' profiles stayed
  unchanged. 0x0200 answers for our user, also from a separate control connection without a
  registered session (0x13 then 0x0200) while another Lectoscan session waits for the button.
- **The selection is taken over when Scan is pressed:** browsing or tapping a profile on the panel
  does not change what 0x0200 reports; it keeps the profile of the last Scan press (here still the
  one from an earlier press). Right after the Scan button, 0x0200 reports the profile shown on the
  panel (checked twice: "Dokumente", then "Quittungen"). So the host must call 0x0200 after it sees
  the button request, as ScanSnap Home does, not earlier.
- The Scan button on the panel is only active while a host is connected (with the app closed the
  panel would not take the press).
- **Limits, tested on the iX1600 (2026-12-13):** 30 profiles for our user were accepted and all
  shown; `icon_id` 1 to 30 all show an icon; a long name (62 characters) is shown cut with "…".
  More than 30 profiles and icons above 30 were not tried.
- **Still open:** which picture each `icon_id` shows (the pictures are PFU's and are not copied);
  what `color_id` does.

## Page counters (`D9`, captured 2026-12-19)

ScanSnap Home 4.1 sends `D9 00 00 00 20 00` on the scan connection (after `12`/`E7`/`12 01 f0` and `C2`)
when its scanner "Details" dialog opens; the reply is 32 bytes: three big-endian u32 counters followed by
20 zero bytes. On the test device all three were 2008, and the dialog showed "Total pages: 2,008", so one
of them is the total page count; the other two are most likely the counters of the roller set and since the
last cleaning (both never reset on this device), which only a reset on the panel or in ScanSnap Home can tell
apart. ScanSnap Home 4.1 shows only the total for the iX1600. No reset command seen yet.

In the code: `cdb::counters` and `parse_counters` in `crates/lectoscan-proto/src/scsi.rs`,
`Session::read_counters` in `crates/lectoscan-net/src/session.rs`.

## Open for Phase 1

- Is 0x0610 needed for a PC-started scan? (A button scan works without it.) Is `F1 0F 01` required?
- Gray and 150/600 dpi blocks (not captured: he did not want to change ScanSnap Home settings).
- Own registration as a new host (flag 5) and the "Lectoscan" profile on the panel.
