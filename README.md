# Onyxscan

Scan with a **ScanSnap iX1600** over Wi-Fi without ScanSnap Home. Onyxscan registers as its own
user on the scanner, so both the PC-started scan and the **Scan button on the touch panel** work.

Status: command-line client in Rust, tested live on one iX1600. A Windows app (Tauri) is planned.
Other ScanSnap models are not supported yet.

## Build

```
cargo build --release
```

The binary is `target/release/onyxscan(.exe)`. Rust 1.100 or newer.

## First use: pair

Quit ScanSnap Home first (only one program can talk to the scanner at a time).

```
onyxscan pair
```

This creates your own identity (`captures/onyxscan-identity.json`), saves a backup of the scanner's
user list next to the scans, and adds the user **Onyxscan** to the scanner. Existing users and
profiles are never changed; Onyxscan refuses to pair if they would be.

Then, on the scanner's touch panel, tap the user name at the top and choose **Onyxscan**, and run
`onyxscan pair` once more. Profiles are stored per user on the scanner, so the Onyxscan profile can
only be written while Onyxscan is selected.

To go back to ScanSnap Home, select your previous user on the panel and start ScanSnap Home.

## Scanning

```
onyxscan scan                 # once, started from the PC (color, 300 dpi, both sides)
onyxscan listen               # wait for the Scan button on the panel, scan, repeat (Ctrl+C ends)
onyxscan status               # paper loaded? button pressed?
onyxscan find                 # search the network for scanners
onyxscan users                # users and profiles on the scanner (read only)
```

Options for `scan` and `listen`: `--dpi 150|300|600` (all tested on the iX1600), `--front-only`
(front side only), `--gray` (8-bit grayscale JPEGs: the scanner sends color, the PC converts). The
older German names `--einseitig`, `--grau` and `liste` still work.

Common options go **before** the command, e.g. `onyxscan --ip 192.0.2.41 scan`:
`--out <dir>` (default `captures/cli`), `--identity <file>`, `--ip <address>`.
Without `--ip`, Onyxscan uses the last address that worked (`scanner.json` next to the identity),
otherwise it searches the network.

Exit codes: 0 ok, 2 no paper, 3 scanner not found, not reachable, busy or Onyxscan not selected,
4 other errors, 130 cancelled with Ctrl+C.

Who may use the scanner is decided on the touch panel: while Onyxscan is selected, ScanSnap Home
cannot connect, and the other way round Onyxscan reports that it is not selected.
If a batch stops after some sheets (e.g. a paper jam), the finished pages are saved first.

## Linux

The app is also packaged for Linux (`.deb`, `.rpm`, AppImage; see `packaging/linux/`). Pages are
turned upright with [Tesseract](https://github.com/tesseract-ocr/tesseract), called as the
`tesseract` program. The `.deb` and `.rpm` recommend it, so apt and dnf install it along with the
app. With the AppImage, install it from your distribution, e.g. Arch:
`pacman -S tesseract tesseract-data-deu tesseract-data-eng`. Without Tesseract, pages are simply
not turned automatically.

## How it works

The iX1600 speaks an unencrypted protocol over UDP 52217 (discovery) and TCP 53218/53219 (scan and
control channel). What Onyxscan knows about it is written down in
[`docs/protocol/ix1600-notes.md`](docs/protocol/ix1600-notes.md).

- `crates/onyxscan-proto`: bytes only (frames, SCSI tunnel, status, user list), no networking
- `crates/onyxscan-net`: connections, pairing, scanning, discovery, and a fake scanner for tests
- `tools/onyxscan-cli`: the `onyxscan` command
- `tools/capture`, `tools/ssnr`: capture and analysis tools used to learn the protocol

## Roadmap

Where Onyxscan is heading — the best scan app for ScanSnap owners on Windows, Linux, macOS and
the phone: [docs/roadmap.md](docs/roadmap.md).

## Built with AI

Onyxscan was developed with the help of AI (Anthropic's Claude). Every change was reviewed and run
through the test suite, and the scanner parts were tested on a real ScanSnap iX1600. The app
itself never sends scans to AI or cloud services: text recognition runs locally.

Contributing: [CONTRIBUTING.md](CONTRIBUTING.md) · AI tools are welcome with disclosure:
[AI_POLICY.md](AI_POLICY.md) · rules for AI agents: [AGENTS.md](AGENTS.md) · security:
[SECURITY.md](SECURITY.md)

## Thanks

The iX1500 write-up of [scansnack](https://github.com/elte0/scansnack) (MIT) was the starting point
for the protocol work. No code was copied from it; the iX1600 differences were found with captures
of ScanSnap Home and live tests.

## License

MIT OR Apache-2.0. Not affiliated with PFU or Ricoh; ScanSnap is their trademark.
