<h1>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/brand/lectoscan-logo-transparent-white.svg">
    <img src="docs/brand/lectoscan-logo-transparent-black.svg" alt="Lectoscan" width="400">
  </picture>
</h1>

Scan with a **ScanSnap iX1600** over Wi-Fi, without ScanSnap Home, without an account, without a
cloud. On Windows and Linux. The **iX1500**, the **iX2500**, the **iX1300**, the **iX500** and the
**iX100**/**iX110** are supported too, untested on a real device yet.

A free, open-source **ScanSnap Home alternative** for the Fujitsu / Ricoh (PFU) ScanSnap iX1600: use
the **ScanSnap iX1600 on Linux** over Wi-Fi, scan straight into **Paperless-ngx**, and keep the Scan
button on the scanner working, on a PC, a Raspberry Pi or a NAS.

Lectoscan registers as its own user on the scanner. Press the **Scan button on the touch panel**
and the pages arrive on your PC: cropped to the paper, turned the right way up, blank backs left
out, saved as a searchable PDF (or as JPEG images) in the folder of the profile you chose.

![Lectoscan's main window: a scanned two-page invoice, cut to the paper and straightened, its blank back sides marked as left out; the profiles at the bottom; on the right the file name, the date, sender, type and subject read from the letter, the folder and Save as PDF](docs/screenshots/main-en.png)

![Demo, about 20 seconds: the Scan button is pressed on the scanner; Lectoscan's small window shows "Scanning", then "Preparing pages", then the invoice's two pages cut to the paper and turned upright, its two blank backs left out; the file is named and saved as a PDF, and a PDF viewer finds a word in it](docs/media/demo.webp)

Website and guide: [lectoscan.com](https://lectoscan.com/)

Formerly called Onyxscan (up to version 0.1.1); Lectoscan takes over its settings on the first start.

## What it does

- Scan from the touch panel's Scan button or from the PC.
- Your profiles show up on the scanner's panel; take over your ScanSnap Home profiles in one click.
- Pages are cut to the paper, straightened, turned upright; blank backs and punch holes go.
- Searchable PDFs with text recognition on your PC, PDF/A or with a password.
- File names from the letter: date, sender, subject, amount.
- Save to folders, the NAS and Paperless-ngx at once, or choose after the scan.
- Receipts into a CSV list, business cards as vCard, an automatic profile that tells them apart.
- Fix pages before saving: crop, turn, join, reorder, correct what was read.
- Continue scanning and sheet-by-sheet scanning, double feed warnings.
- Runs without a PC on a Raspberry Pi, NAS or in Docker, with AirScan for phones and Macs.
- Home Assistant and scripts via MQTT and a local API.
- Quiet in the notification area, reconnects by itself, signed updates on your click.
- English and German.

## Download and install

Get the newest version from the [Releases](https://github.com/Ariazonaa/lectoscan/releases) page.

- **Windows 10/11**: `Lectoscan_<version>_x64-setup.exe`, installs for your user, no admin rights.
- **Linux**: `.deb`, `.rpm` or AppImage. For text recognition install Tesseract
  (the `.deb` and `.rpm` pull it in; Arch: `pacman -S tesseract tesseract-data-deu tesseract-data-eng`).

#### "Windows protected your PC"

Lectoscan is free and open source, and its installer is not signed with a paid code-signing
certificate. Windows SmartScreen may therefore warn when you start the downloaded installer. To
install anyway, click **More info**, then **Run anyway**. The installer and every update are
built on GitHub from this repository; updates are additionally signed, and Lectoscan refuses an
update whose signature does not match.

## First use

1. Start Lectoscan. It finds the scanner in your Wi-Fi.
2. Click **Pair with the scanner**. Lectoscan adds itself as its own user; other users stay untouched.
3. On the scanner's touch panel, tap the user name at the top and choose **Lectoscan**.

Only one program can use the scanner at a time: to go back to ScanSnap Home, choose your old user
on the panel.

The **iX1300** has no touch panel and no users: set it up once with ScanSnap Home (Wi-Fi setup),
then quit ScanSnap Home and click **Pair with the scanner**. Lectoscan uses the computer ScanSnap
Home registered on the scanner and writes nothing to it; while Lectoscan runs, ScanSnap Home cannot
use the scanner, and the other way round.

The **iX500**, **iX100** and **iX110** have no touch panel either: quit ScanSnap Home and click
**Pair with the scanner**. Lectoscan registers with the scanner's Wi-Fi password (unless it was
changed, the last four digits of the serial number; otherwise the setup asks for it) and uses the
computer ScanSnap Home set up on the scanner.

## Supported scanners

| Model | Status |
| --- | --- |
| ScanSnap iX1600 | **Supported** (tested on the device) |
| ScanSnap iX1500 | **Supported**, untested on a real device, [reports welcome](https://github.com/Ariazonaa/lectoscan/issues/new?template=scanner-report.yml) |
| ScanSnap iX2500 | **Supported**, untested on a real device, [reports welcome](https://github.com/Ariazonaa/lectoscan/issues/new?template=scanner-report.yml) |
| ScanSnap iX1300 | **Supported**, untested on a real device, [reports welcome](https://github.com/Ariazonaa/lectoscan/issues/new?template=scanner-report.yml) |
| ScanSnap iX500 | **Supported**, untested on a real device, [reports welcome](https://github.com/Ariazonaa/lectoscan/issues/new?template=scanner-report.yml) |
| ScanSnap iX100, iX110 | **Supported**, untested on a real device, [reports welcome](https://github.com/Ariazonaa/lectoscan/issues/new?template=scanner-report.yml) |
| USB-only models (iX1400, iX2400, S1300i, S1100i, SV600) | Later, with a USB transport |

Details for every model: [docs/scanners-scansnap-wifi.md](docs/scanners-scansnap-wifi.md).

**Do you own one of the planned models?** You can make it work: a short network capture of
ScanSnap Home scanning one page is enough to start. Open a
[scanner support issue](https://github.com/Ariazonaa/lectoscan/issues/new?template=scanner.yml);
it explains how to record the capture and how to share it safely (in the issue with identifiers
removed, or privately by e-mail). See [CONTRIBUTING.md](CONTRIBUTING.md).

## ScanSnap iX1600 on Linux

Lectoscan talks to the scanner over Wi-Fi itself, so no ScanSnap Home, Wine or Windows VM is needed.
Without Tesseract pages are not turned upright and PDFs have no text layer.

## Raspberry Pi, NAS, Docker, Home Assistant

`lectoscan-service` runs Lectoscan without a window, so the Scan button works with no PC switched on.
It can also offer the scanner to phones and Macs as an AirScan scanner, and talk to Home Assistant
over MQTT. Setup, the command line and the API: [docs/advanced.md](docs/advanced.md) and the
[guide](https://lectoscan.com/guide.html#headless).

## Building from source

```
cargo test --workspace
cd apps/lectoscan && npm ci && npx tauri build
```

Rust 1.100 or newer; on Linux the WebKitGTK development packages (see `packaging/linux/Dockerfile`).

## How it works

The iX1600 speaks an unencrypted protocol over UDP 52217 (discovery) and TCP 53218/53219 (scan and
control channel). What Lectoscan knows about it is written down in
[`docs/protocol/ix1600-notes.md`](docs/protocol/ix1600-notes.md).

- `crates/lectoscan-proto`: bytes only (frames, SCSI tunnel, status, user list), no networking
- `crates/lectoscan-net`: connections, pairing, scanning, discovery, and a fake scanner for tests
- `crates/lectoscan-doc`: cropping, turning, blank pages, text recognition, PDF
- `crates/lectoscan-app`: settings, profiles, saving, updates, languages: everything without a window
- `apps/lectoscan`: the desktop app (Tauri 2)
- `tools/lectoscan-cli`: the `lectoscan` command, including `lectoscan capture analyse` and `redact` for packet captures; `tools/capture`: recording captures on Windows

## Built with AI

Lectoscan was developed with the help of AI (Anthropic's Claude). Every change was reviewed and run
through the test suite, and the scanner parts were tested on a real ScanSnap iX1600. The app
itself never sends scans to AI or cloud services: text recognition runs locally.

Contributing: [CONTRIBUTING.md](CONTRIBUTING.md) · AI tools are welcome with disclosure:
[AI_POLICY.md](AI_POLICY.md) · rules for AI agents: [AGENTS.md](AGENTS.md) · security:
[SECURITY.md](SECURITY.md)

## Thanks

The iX1500 write-up of [scansnack](https://github.com/elte0/scansnack) (MIT) was the starting point
for the protocol work; the iX1600 differences were found with captures of ScanSnap Home and live
tests. The iX1500 support is built from scansnack's documented bytes and sequences, the iX2500
support from the protocol description of [snapctl](https://github.com/thecodinglab/snapctl) (MIT),
the iX1300 support from [ix1300-wifi](https://github.com/zer0pwned/ix1300-wifi) (MIT) and
[scansnap-vens](https://github.com/P4suta/scansnap-vens) (MIT OR Apache-2.0), the iX500 and iX100
support from scansnack's iX500 and iX100 write-ups with facts from
[AirScap](https://github.com/mzyy94/AirScap) and [Open ScanSnap](https://github.com/thomergil/open-scansnap)
(MIT) (all credited in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)).

## License

MIT OR Apache-2.0. Not affiliated with PFU or Ricoh; ScanSnap is their trademark.
