# Onyxscan

Scan with a **ScanSnap iX1600** over Wi-Fi, without ScanSnap Home, without an account, without a
cloud. On Windows and Linux. The **iX1500** is supported too, untested on a real device yet.

A free, open-source **ScanSnap Home alternative** for the Fujitsu / Ricoh (PFU) ScanSnap iX1600: use
the **ScanSnap iX1600 on Linux** over Wi-Fi, scan straight into **Paperless-ngx**, and keep the Scan
button on the scanner working, on a PC, a Raspberry Pi or a NAS.

Onyxscan registers as its own user on the scanner. Press the **Scan button on the touch panel**
and the pages arrive on your PC: cropped to the paper, turned the right way up, blank backs left
out, saved as a searchable PDF (or as JPEG images) in the folder of the profile you chose.

![Onyxscan's main window: a scanned two-page invoice, cut to the paper and straightened, its blank back sides marked as left out; the profiles at the bottom, file name, folder and Save as PDF on the right](docs/screenshots/main-en.png)

![Demo, about 20 seconds: the Scan button is pressed on the scanner; Onyxscan's small window shows "Scanning", then "Preparing pages", then the invoice's two pages cut to the paper and turned upright, its two blank backs left out; the file is named and saved as a PDF, and a PDF viewer finds a word in it](docs/media/demo.webp)

Website and guide: [ariazonaa.github.io/onyxscan](https://ariazonaa.github.io/onyxscan/)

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

Get the newest version from the [Releases](https://github.com/Ariazonaa/onyxscan/releases) page.

- **Windows 10/11**: `Onyxscan_<version>_x64-setup.exe`, installs for your user, no admin rights.
- **Linux**: `.deb`, `.rpm` or AppImage. For text recognition install Tesseract
  (the `.deb` and `.rpm` pull it in; Arch: `pacman -S tesseract tesseract-data-deu tesseract-data-eng`).

#### "Windows protected your PC"

Onyxscan is free and open source, and its installer is not signed with a paid code-signing
certificate. Windows SmartScreen may therefore warn when you start the downloaded installer. To
install anyway, click **More info**, then **Run anyway**. The installer and every update are
built on GitHub from this repository; updates are additionally signed, and Onyxscan refuses an
update whose signature does not match.

## First use

1. Start Onyxscan. It finds the scanner in your Wi-Fi.
2. Click **Pair with the scanner**. Onyxscan adds itself as its own user; other users stay untouched.
3. On the scanner's touch panel, tap the user name at the top and choose **Onyxscan**.

Only one program can use the scanner at a time: to go back to ScanSnap Home, choose your old user
on the panel.

## Supported scanners

| Model | Status |
| --- | --- |
| ScanSnap iX1600 | **Supported** (tested on the device) |
| ScanSnap iX1500 | **Supported**, untested on a real device, [reports welcome](https://github.com/Ariazonaa/onyxscan/issues/new?template=scanner-report.yml) |
| ScanSnap iX1300, iX500, iX100, iX2500 | Planned; need captures or a test device |
| USB-only models (iX1400, iX2400, S1300i, S1100i, SV600) | Later, with a USB transport |

Details for every model: [docs/scanners-scansnap-wifi.md](docs/scanners-scansnap-wifi.md).
The website's model list (`site/models.json`) must say the same; a test compares the two.

**Do you own one of the planned models?** You can make it work: a short network capture of
ScanSnap Home scanning one page is enough to start. Open a
[scanner support issue](https://github.com/Ariazonaa/onyxscan/issues/new?template=scanner.yml);
it explains how to record the capture and how to share it safely (in the issue with identifiers
removed, or privately by e-mail). See [CONTRIBUTING.md](CONTRIBUTING.md).

## ScanSnap iX1600 on Linux

Onyxscan talks to the scanner over Wi-Fi itself, so no ScanSnap Home, Wine or Windows VM is needed.
Without Tesseract pages are not turned upright and PDFs have no text layer.

## Raspberry Pi, NAS, Docker, Home Assistant

`onyxscan-service` runs Onyxscan without a window, so the Scan button works with no PC switched on.
It can also offer the scanner to phones and Macs as an AirScan scanner, and talk to Home Assistant
over MQTT. Setup, the command line and the API: [docs/advanced.md](docs/advanced.md) and the
[guide](https://ariazonaa.github.io/onyxscan/guide.html#headless).

## Building from source

```
cargo test --workspace
cd apps/onyxscan && npm ci && npx tauri build
```

Rust 1.100 or newer; on Linux the WebKitGTK development packages (see `packaging/linux/Dockerfile`).

## How it works

The iX1600 speaks an unencrypted protocol over UDP 52217 (discovery) and TCP 53218/53219 (scan and
control channel). What Onyxscan knows about it is written down in
[`docs/protocol/ix1600-notes.md`](docs/protocol/ix1600-notes.md).

- `crates/onyxscan-proto`: bytes only (frames, SCSI tunnel, status, user list), no networking
- `crates/onyxscan-net`: connections, pairing, scanning, discovery, and a fake scanner for tests
- `crates/onyxscan-doc`: cropping, turning, blank pages, text recognition, PDF
- `crates/onyxscan-app`: settings, profiles, saving, updates, languages: everything without a window
- `apps/onyxscan`: the desktop app (Tauri 2)
- `tools/onyxscan-cli`: the `onyxscan` command, including `onyxscan capture analyse` and `redact` for packet captures; `tools/capture`: recording captures on Windows

## Built with AI

Onyxscan was developed with the help of AI (Anthropic's Claude). Every change was reviewed and run
through the test suite, and the scanner parts were tested on a real ScanSnap iX1600. The app
itself never sends scans to AI or cloud services: text recognition runs locally.

Contributing: [CONTRIBUTING.md](CONTRIBUTING.md) · AI tools are welcome with disclosure:
[AI_POLICY.md](AI_POLICY.md) · rules for AI agents: [AGENTS.md](AGENTS.md) · security:
[SECURITY.md](SECURITY.md)

## Thanks

The iX1500 write-up of [scansnack](https://github.com/elte0/scansnack) (MIT) was the starting point
for the protocol work; the iX1600 differences were found with captures of ScanSnap Home and live
tests. The iX1500 support is built from scansnack's documented bytes and sequences (credited in
[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)).

## License

MIT OR Apache-2.0. Not affiliated with PFU or Ricoh; ScanSnap is their trademark.
