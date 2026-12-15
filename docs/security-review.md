# Security review: data from the network

Review of everything Onyxscan reads from the local network (a malicious device can answer instead
of the scanner) and of the command-line tool's capture reader (pcap files from anywhere).
December 2026, branch `secnet`. The updater, PDF encryption, the password store and save paths
were reviewed separately.

## Scope

- `crates/onyxscan-proto`: frames, SCSI replies and sense data, INQUIRY, status (C2), reply
  codes, the user and profile list (JSON), discovery replies, the JPEG header patch.
- `crates/onyxscan-net`: transport, session (scan loop), search, pairing, button wait.
- The path of a received JPEG into `onyxscan-doc` (decode, size limits).
- `onyxscan capture analyse` and `capture redact` (`tools/onyxscan-cli/src/capture`).

## Findings and fixes

| Severity | Finding | Fix |
|---|---|---|
| Medium | A device could send a page side of up to 256 chunks of 64 MiB (16 GiB) per side. | At most 128 MiB per side (`MAX_PAGE_BYTES`); the scan stops with an error, earlier sheets are kept. |
| Medium | A device that never reports an empty feeder made the scan loop run forever, every sheet kept in memory (a scan cannot be cancelled). | At most 1000 sheets per scan (`MAX_SHEETS`; the feeder holds 50). |
| Low | A search kept every different discovery reply: a flood of datagrams grew the list without bound (and the duplicate check quadratically). | At most 256 replies per search (`MAX_REPLIES`). |
| Low | Model names from discovery replies were taken as they came (lossy UTF-8): escape sequences and line breaks reached the terminal (`onyxscan find`) and the window. | Only printable ASCII, everything else `?`. User and profile names printed by `onyxscan list` lose control and direction characters. |
| Low | Found by fuzzing: a long number in another user's entry of the scanner's list (e.g. `5.5e49` with many digits) was written back slightly changed (`serde_json` parsed it to the nearest but one float). Onyxscan promises to leave other entries unchanged. | `serde_json` with `float_roundtrip`: numbers are written back as read. |
| Low | `capture analyse/redact`: a pcapng simple packet block of 12 bytes panicked (slice out of range). | Skipped as metadata. |
| Low | `capture analyse/redact`: TCP sequence numbers far apart were filled with zeros, up to 2 GiB per gap and direction. | Gaps are filled only up to four times the data seen; the stream ends at a larger gap. |
| Low | `capture redact` panicked on payload placed past a stream's end (reachable with the gap limit). | Such payload is blanked. |
| Info | `json_reply`: `36 + length` could overflow on 32-bit targets. | Saturating addition. |

Every fix has a regression test (`onyxscan-proto`, `onyxscan-net` session/find tests, CLI capture
tests).

## Judged safe, and why

- **Frames**: the length field is checked (16 bytes to 64 MiB) before anything is buffered; every
  connect, send and receive has a time limit (300 ms to 20 s), so a device that trickles bytes or
  never stops sending is cut off; a reply too short or with a bad magic ends the channel.
- **SCSI replies, sense, status, image info, INQUIRY**: all reads go through length checks or
  `get()`; the READ chunk counter is a checked `u8`; INQUIRY text is reduced to printable ASCII.
- **User list JSON**: bounded by the frame limit; `serde_json` stops at nesting depth 128. Before
  anything is written the new list is compared entry by entry with the old one (other users and
  profiles unchanged and in place); a foreign identity or a list without selection is refused.
  JSON sent to the scanner is built with `serde_json` escaping.
- **JPEG**: the height patch only lowers the header height and changes two bytes; decoding uses
  the `image` crate's default limit (512 MiB per image), so a header claiming 60000 x 60000 px is
  refused before allocating (test in `onyxscan-doc`). A width and height from the image info are
  used for the PDF only when the JPEG cannot be decoded; wrong values give a distorted page, nothing
  more.
- **Names and paths**: nothing the device sends reaches a file name (names come from the
  settings, date and profile). Log lines are flattened to one line and redacted; the window shows
  device texts with `textContent`, never as HTML.
- **Ports**: the ports announced in a discovery reply are not used; Onyxscan connects to the
  standard ports of the answering address.
- No `unsafe` in `onyxscan-proto`, `onyxscan-net` and the capture reader.

## Fuzzing

Targets in `fuzz/` (how to run: `fuzz/README.md`), run with cargo-fuzz in a Linux container,
one process per target, `-rss_limit_mb=2048`, debug assertions on (overflow checks):

| Target | Time | Runs | Crashes |
|---|---|---|---|
| `frame` | 25 min | 13.4 million | none |
| `discovery` | 25 min | 26.0 million | none |
| `status_sense` | 15 min | 7.9 million | none |
| `jpeg_header` | 15 min | 36.6 million | none |
| `users_json` | 47 min | 4.2 million | 1 (numbers written back changed, see above; fixed, then 25 min clean) |
| `jpeg_decode` | 50 min (25 min with inputs up to 4 KB) | 0.22 million | none; peak memory 687 MB |
| `pcap` | 105 CPU minutes (30 min, then 3 processes for 25 min) | 1.37 million | none (the two capture bugs above were found by review and tests first) |

About 4.7 CPU hours in all (December 2026, nightly 1.102). No target exceeded 700 MB.

## Residual risks

- **No authentication in the protocol.** Any device on the network can answer a search or take over
  the remembered address. It then receives what a registration carries (host ID, user and profile
  ID, the network card's MAC, the PC's address and time zone), enough to register as Onyxscan at the
  real scanner, which anyone on the network can do anyway. It can deliver pages of its choosing
  into a scan (they are saved and read by the text recognition) and refuse or answer pairing. It
  cannot choose file names or folders, run code or, after the fixes above, exhaust the memory.
  Its address is remembered until a connection to it fails. Onyxscan has no way to tell the real
  scanner from a copy (the INQUIRY data and serial number can be copied too): use it in a network
  you trust (see `SECURITY.md`).
- **Memory while preparing pages**: up to 8 pages are prepared side by side (2 at 600 dpi), each
  allowed up to 512 MiB decoded plus working copies; a malicious device could make one scan take
  several GB for a moment.
- **Pairing backup**: the list read before pairing is stored as a backup file as it came (up to
  the 64 MiB frame limit).
