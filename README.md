<h1>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/brand/lectoscan-logo-transparent-white.svg">
    <img src="docs/brand/lectoscan-logo-transparent-black.svg" alt="Lectoscan" width="400">
  </picture>
</h1>

I have a ScanSnap iX1600 (made by PFU, sold as Fujitsu and now as Ricoh) and wanted to use it without
ScanSnap Home. Lectoscan is what came out of
that: a free, open-source ScanSnap Home alternative that scans over Wi-Fi or USB on Windows and Linux,
and now over Wi-Fi on macOS too (new, not tested much yet).
No account, no cloud.

You press Scan on the scanner, and a few seconds later the pages are on your PC as a searchable
PDF, cut to the paper, the right way up and without the blank backs. It can also send them straight
to Paperless-ngx, or run on a Raspberry Pi so the Scan button works with the PC switched off.

![Lectoscan's main window: a scanned two-page invoice, cut to the paper and straightened, the page tools above it, below it the scanned pages with the blank back sides marked as left out; the profiles and the scanner's state on the left; on the right the file name, the date, sender, type and subject read from the letter, the folder and Save as PDF](docs/screenshots/main-en.png)

![Demo, about 20 seconds: the Scan button is pressed on the scanner; Lectoscan's small window shows "Scanning", then "Preparing pages", then the invoice's two pages cut to the paper and turned upright, its two blank backs left out; the file is named and saved as a PDF, and a PDF viewer finds a word in it](docs/media/demo.webp)

Website and guide: [lectoscan.com](https://lectoscan.com/)

## What it does

- Your profiles show up on the scanner's touch panel, like with ScanSnap Home. You can copy your
  ScanSnap Home profiles over in one click.
- Pages get cropped, straightened and turned upright. Blank backs and punch holes are removed.
- Text recognition runs on your PC, so the PDFs are searchable. PDF/A and password-protected PDFs
  work too. For receipts, tables and faint print you can load PaddleOCR in the settings.
- The file name comes from the letter: date, sender, subject, amount.
- One scan can go to a folder, the NAS, Nextcloud (WebDAV), S3 storage and Paperless-ngx at the
  same time. Or you pick where it goes after scanning.
- Receipts end up in a CSV list and business cards as vCards.
- Before saving you can crop, turn, reorder and join pages, and fix anything that was read wrong.
- It warns about double feeds and can keep scanning into the same document.
- On a Raspberry Pi, a NAS or in Docker it runs without a window.
- Phones and Macs can scan through it with AirScan, switch it on in the settings.
- Home Assistant and your own scripts can talk to it over MQTT or a local API.
- On Linux it also works with scanners of other makers that SANE knows.
- It sits in the notification area, reconnects on its own and updates when you click.
- English, German, French, Spanish and Italian, with dark and light themes and a glass one.

![The same invoice in the main window with the theme Glass: see-through panels on a dark red background](docs/screenshots/main-glass-en.png)

## Download

Grab the newest version from [Releases](https://github.com/Ariazonaa/lectoscan/releases).

- **Windows 10/11**: `Lectoscan_<version>_x64-setup.exe`. It installs for your user, no admin
  rights needed.
- **macOS 12 or newer**, Apple Silicon and Intel: `Lectoscan_<version>_universal.dmg`. New and not
  tested much yet. Text recognition is built into macOS.
- **Linux**: `.deb`, `.rpm`, AppImage or [Flatpak](docs/advanced.md#flatpak-linux). The Flatpak brings
  everything along. Otherwise text recognition needs Tesseract, adding pages from PDF
  files needs Poppler. The `.deb` and `.rpm` install both for you; on Arch run
  `pacman -S tesseract tesseract-data-deu tesseract-data-eng poppler`.

#### "Windows protected your PC"

The installer isn't signed with a paid certificate yet, so Windows SmartScreen may warn you. Click
**More info**, then **Run anyway**. Every installer is built on GitHub from this repository, and
updates are signed: Lectoscan won't install an update whose signature doesn't match.

#### "Lectoscan" Not Opened on a Mac

The Mac app isn't notarized by Apple yet, so macOS blocks it the first time and offers to move it
to the Bin. Click **Done** instead. Drag it into Applications and start it once. Then open **System Settings > Privacy & Security** and click
**Open Anyway**. On macOS 14 and older you can also right-click the app and choose **Open**.

When macOS asks whether Lectoscan may find devices on your local network, click **Allow**.
Without it Lectoscan can't reach the scanner and says so. You can change it later under
**System Settings > Privacy & Security > Local Network**.

## Getting started

1. Start Lectoscan. It finds the scanner on your Wi-Fi.
2. Click **Pair with the scanner**. Lectoscan adds itself as a new user on the scanner and leaves
   the other users alone.
3. On the touch panel, tap the user name at the top and pick **Lectoscan**.

With a USB cable (Windows and Linux) there is nothing to pair: plug it in and scan. On an iX1600,
switch Wi-Fi off on the scanner first. [docs/usb.md](docs/usb.md) has the details, also for Linux.

Only one program can use the scanner at a time. To go back to ScanSnap Home, pick your old user on
the panel.

The iX1300, iX500, iX100 and iX110 have no touch panel, so setup works a bit differently:

- **iX1300**: set it up once with ScanSnap Home, quit ScanSnap Home, then click **Pair with the
  scanner**. Lectoscan uses the computer entry ScanSnap Home left on the scanner and doesn't change
  anything on it.
- **iX500, iX100, iX110**: quit ScanSnap Home and click **Pair with the scanner**. Lectoscan logs
  in with the scanner's Wi-Fi password. If you never changed it, that's the last four digits of
  the serial number and you won't be asked.

## Supported scanners

| Model | Support | Tested on a real scanner |
| --- | --- | --- |
| ScanSnap iX1600 | Supported | Yes |
| ScanSnap iX1500 | Supported | Not yet, [reports welcome](https://github.com/Ariazonaa/lectoscan/issues/new?template=scanner-report.yml) |
| ScanSnap iX2500 | Supported | Not yet, [reports welcome](https://github.com/Ariazonaa/lectoscan/issues/new?template=scanner-report.yml) |
| ScanSnap iX1300 | Supported | Yes |
| ScanSnap iX500 | Supported | Yes, except 150 dpi |
| ScanSnap iX100, iX110 | Supported | Not yet, [reports welcome](https://github.com/Ariazonaa/lectoscan/issues/new?template=scanner-report.yml) |
| ScanSnap iX1400 | Supported, USB only | Not yet, [reports welcome](https://github.com/Ariazonaa/lectoscan/issues/new?template=scanner-report.yml) |
| iX2400, S1300i, S1100i, SV600 (USB only) | Later | |

USB works on Windows and Linux. I tried it on my iX1600. It should also work with the iX1500, iX1400,
iX1300, iX500 and iX100, but nobody has tried those over USB yet.

I only own an iX1600. The other models are built from protocol notes other people published and
tested against a simulated scanner. If you have one of them, please try it and tell me what
happened, good or bad. That's the only way they get from "not yet" to "yes", like the iX1300
and the iX500 did thanks to users.

More about each model: [docs/scanners-scansnap-wifi.md](docs/scanners-scansnap-wifi.md).

Got a model that isn't on the list? A short network capture of ScanSnap Home scanning one page is
enough to get started. The [scanner support issue](https://github.com/Ariazonaa/lectoscan/issues/new?template=scanner.yml)
explains how to record it and share it safely, and [CONTRIBUTING.md](CONTRIBUTING.md) has the rest.

## ScanSnap iX1600 on Linux

Lectoscan talks to the scanner itself, over Wi-Fi or USB, so you don't need ScanSnap Home, Wine or a
Windows VM. Without Tesseract the pages aren't turned upright and the PDFs have no text layer.

## Raspberry Pi, NAS, Docker, Home Assistant

`lectoscan-service` is Lectoscan without the window. Put it on a Raspberry Pi or a NAS and the Scan
button works even when your PC is off. There is a ready-made Docker image for both:
`ghcr.io/ariazonaa/lectoscan-service`. You pair, scan and change profiles in the browser. Setup, the command line and the API are in
[docs/advanced.md](docs/advanced.md) and the [guide](https://lectoscan.com/guide.html#headless).

## Building from source

```
cargo test --workspace
cd apps/lectoscan && npm ci && npx tauri build
```

You need Rust 1.100 or newer, and on Linux the WebKitGTK development packages (see
`packaging/linux/Dockerfile`).

## How it works

The iX1600 speaks an unencrypted protocol: discovery over UDP 52217, scanning and control over TCP
53218 and 53219. Everything I found out about it is in
[`docs/protocol/ix1600-notes.md`](docs/protocol/ix1600-notes.md).

- `crates/lectoscan-proto`: the bytes (frames, SCSI tunnel, status, user list), no networking
- `crates/lectoscan-net`: connecting, pairing, scanning, discovery, and a fake scanner for tests
- `crates/lectoscan-doc`: cropping, turning, blank pages, text recognition, PDF
- `crates/lectoscan-app`: settings, profiles, saving, updates, languages, everything without a window
- `apps/lectoscan`: the desktop app (Tauri 2)
- `tools/lectoscan-cli`: the `lectoscan` command, including `capture analyse` and `redact` for
  packet captures; `tools/capture` records captures on Windows

## Built with AI

I built Lectoscan with a lot of help from AI (Anthropic's Claude). Every change went through the
test suite, and the scanner code was tested on my iX1600. The app itself never sends your scans to
an AI or any cloud service; text recognition runs on your machine.

Questions and ideas: [Discussions](https://github.com/Ariazonaa/lectoscan/discussions) · Contributing: [CONTRIBUTING.md](CONTRIBUTING.md) · AI tools are fine if you say so:
[AI_POLICY.md](AI_POLICY.md) · rules for AI agents: [AGENTS.md](AGENTS.md) · security:
[SECURITY.md](SECURITY.md)

## Thanks

This project stands on other people's protocol work:

- [scansnack](https://github.com/elte0/scansnack) (MIT): its iX1500 notes were where I started, and
  the iX1500, iX500 and iX100 support is built from them
- [snapctl](https://github.com/thecodinglab/snapctl) (MIT) for the iX2500
- [ix1300-wifi](https://github.com/zer0pwned/ix1300-wifi) (MIT) and
  [scansnap-vens](https://github.com/P4suta/scansnap-vens) (MIT OR Apache-2.0) for the iX1300
- [AirScap](https://github.com/mzyy94/AirScap) and
  [Open ScanSnap](https://github.com/thomergil/open-scansnap) (MIT) for details on the iX500

The iX1600 parts come from my own captures of ScanSnap Home. Full credits are in
[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).

## License

MIT OR Apache-2.0. Not affiliated with PFU, Ricoh or Fujitsu; ScanSnap is a trademark of PFU.
