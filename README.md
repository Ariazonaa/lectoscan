<h1>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/brand/lectoscan-logo-transparent-white.svg">
    <img src="docs/brand/lectoscan-logo-transparent-black.svg" alt="Lectoscan" width="400">
  </picture>
</h1>

Lectoscan is a free, open-source scanner app for Fujitsu and Ricoh ScanSnap scanners. It replaces ScanSnap Home.

Press Scan on the scanner and the pages are saved on your PC as a searchable PDF, cropped, straightened and
without blank backs. No account, no cloud.

Windows, macOS and Linux, over Wi-Fi or a USB cable. The Mac app is new and not tested much yet.

**[Download](https://github.com/Ariazonaa/lectoscan/releases/latest)** · [Website and guide](https://lectoscan.com/) · [Questions and ideas](https://github.com/Ariazonaa/lectoscan/discussions)

![Demo, about 20 seconds: the Scan button is pressed on the scanner; Lectoscan's small window shows "Scanning", then "Preparing pages", then the invoice's two pages cut to the paper and turned upright, its two blank backs left out; the file is named and saved as a PDF, and a PDF viewer finds a word in it](docs/media/demo.webp)

## Supported scanners

| Model | Support | Tested on a real scanner |
| --- | --- | --- |
| ScanSnap iX1600 | Supported | Yes |
| ScanSnap iX1500 | Supported | Not yet, [reports welcome](https://github.com/Ariazonaa/lectoscan/issues/new?template=scanner-report.yml) |
| ScanSnap iX2500 | Supported | Yes, without profiles on its display |
| ScanSnap iX1300 | Supported | Yes |
| ScanSnap iX500 | Supported | Yes, except 150 dpi |
| ScanSnap iX100 | Supported | Yes |
| ScanSnap iX110 | Supported | Not yet, [reports welcome](https://github.com/Ariazonaa/lectoscan/issues/new?template=scanner-report.yml) |
| ScanSnap iX1400 | Supported, USB only | Not yet, [reports welcome](https://github.com/Ariazonaa/lectoscan/issues/new?template=scanner-report.yml) |
| ScanSnap S1500, S500M | Supported, USB only | Yes, on Windows |
| ScanSnap S1500M, S500, S510, S510M | Supported, USB only | Not yet, [reports welcome](https://github.com/Ariazonaa/lectoscan/issues/new?template=scanner-report.yml) |
| iX2400, S1300i, S1100i, SV600 (USB only) | Later | |

The iX1600, iX2500, iX1300, iX500, iX100, S1500 and S500M were tested on real scanners. Support for the others is built from protocol notes
and tested against a simulated scanner. If you have one of them, please report how it went, good or bad.
More about each model: [docs/scanners-scansnap-wifi.md](docs/scanners-scansnap-wifi.md).

USB is tested on the iX1600, S1500 and S500M. It should also work with the iX1500, iX1400, iX1300, iX500 and iX100:
[docs/usb.md](docs/usb.md). Network scanners of other makers with AirScan should work too, tried with simulators
only so far, and on Linux those that SANE knows: [other scanners](docs/advanced.md#scanners-of-other-makers).

Your model is missing? A short network capture of ScanSnap Home scanning one page is enough to start.
The [scanner issue](https://github.com/Ariazonaa/lectoscan/issues/new?template=scanner.yml) explains how to
record and share it safely.

## What it does

![Lectoscan's main window: a scanned two-page invoice, cut to the paper and straightened, the page tools above it, below it the scanned pages with the blank back sides marked as left out; the profiles and the scanner's state on the left; on the right the file name, the date, sender, type and subject read from the letter, the folder and Save as PDF](docs/screenshots/main-en.png)

- Your profiles show up on the scanner's touch panel. You can copy your ScanSnap Home profiles over.
- Text recognition runs on your PC. The file name comes from the letter: date, sender, subject, amount.
- One scan can go to a folder, the NAS, Nextcloud (WebDAV), S3 and Paperless-ngx at the same time. If one of them is away, it gets the file later.
- If the power goes in the middle of a scan, the pages are still there afterwards.
- Before saving you can crop, turn, reorder and join pages, and fix what was read wrong.
- Receipts end up in a CSV list and business cards as vCards.
- It removes punch holes, warns about double feeds and can keep scanning into the same document.
- PDF/A, password-protected PDFs, and PaddleOCR for receipts and faint print.
- Phones and Macs can scan through it with AirScan, switch it on in the settings.
- Home Assistant and your own scripts can talk to it over MQTT or a local API.
- English, German, French, Spanish and Italian.

## Install

Get the file for your system from [Releases](https://github.com/Ariazonaa/lectoscan/releases/latest):

| System | File |
| --- | --- |
| Windows 10/11 | `x64-setup.exe` |
| macOS 12 or newer | `universal.dmg` |
| Linux | `.deb`, `.rpm`, AppImage or [Flatpak](docs/advanced.md#flatpak-linux) |
| Raspberry Pi, NAS, server | [Docker image or service](docs/advanced.md#headless-raspberry-pi-nas-docker) |

On a Raspberry Pi or a NAS the Scan button works with your PC switched off. You pair, scan and change profiles
in the browser.

The app isn't signed with a paid certificate, so Windows warns at the first start: click **More info**, then
**Run anyway**. macOS blocks it at first. [docs/install.md](docs/install.md) shows how to open it there,
and what Linux needs for text recognition.

## First scan

1. Quit ScanSnap Home. Only one program can use the scanner at a time.
2. Start Lectoscan and click **Pair with the scanner**. It adds its own user and
   leaves the others alone.
3. On a scanner with a touch panel, tap the user name at the top and pick **Lectoscan**.
4. Put paper in and press Scan.

With a USB cable there is nothing to pair: plug it in and scan. On an iX1600, switch Wi-Fi off on the scanner
first. The iX1300, iX500, iX100 and iX110 pair a bit differently, see
[docs/install.md](docs/install.md#scanners-without-a-touch-panel). To go back to ScanSnap Home, quit Lectoscan
and pick your old user on the panel.

## Contributing

```
cargo test --workspace
cd apps/lectoscan && npm ci && npx tauri build
```

You need Rust 1.100 or newer, on Linux also the WebKitGTK packages from `packaging/linux/Dockerfile`.
[CONTRIBUTING.md](CONTRIBUTING.md) has the rest. The scanner's protocol is described in
[docs/protocol/ix1600-notes.md](docs/protocol/ix1600-notes.md).
Security problems: [SECURITY.md](SECURITY.md).

Lectoscan is built with a lot of help from AI (Anthropic's Claude) and tested on a real iX1600. The app itself
never sends your scans to an AI. AI tools are fine for contributions too if you say so:
[AI_POLICY.md](AI_POLICY.md).

## Thanks

This project stands on other people's protocol work:

- [scansnack](https://github.com/elte0/scansnack) (MIT) for the iX1500, iX500 and iX100
- [snapctl](https://github.com/thecodinglab/snapctl) (MIT) for the iX2500
- [ix1300-wifi](https://github.com/zer0pwned/ix1300-wifi) (MIT) and
  [scansnap-vens](https://github.com/P4suta/scansnap-vens) (MIT OR Apache-2.0) for the iX1300
- [AirScap](https://github.com/mzyy94/AirScap) and
  [Open ScanSnap](https://github.com/thomergil/open-scansnap) (MIT) for details on the iX500

The iX1600 parts come from own captures of ScanSnap Home. Full credits are in
[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).

## License

MIT OR Apache-2.0. Not affiliated with PFU, Ricoh or Fujitsu; ScanSnap is a trademark of PFU.
