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

| | |
| --- | --- |
| <img src="docs/screenshots/quick-en.png" width="230" alt="The small window after pressing the Scan button on the scanner: a scanned receipt, its file name and Save"> | <img src="docs/screenshots/quick-scanning-en.png" width="230" alt="The small window right after pressing the Scan button on the scanner, while the paper is still being fed"> |
| <img src="docs/screenshots/settings-en.png" width="420" alt="Settings: scanner address, what the Scan button does, the list of profiles and whether they show on the scanner's panel"> | <img src="docs/screenshots/profile-editor-en.png" width="420" alt="Editing a profile: name, folder, file name with placeholders from the document's text, icon on the panel, resolution, colour mode, sides, format, splitting into documents and PDF protection"> |
| <img src="docs/screenshots/import-en.png" width="420" alt="Taking over ScanSnap Home's profiles: what was found and where Onyxscan differs"> | |

Screenshots and the demo below with made-up pages and profiles, in the English interface (the same
screenshots in German: `docs/screenshots/*-de.png`).
How they are made: `tools/app-test/README.md`.

Website: [ariazonaa.github.io/onyxscan](https://ariazonaa.github.io/onyxscan/)

## What it does

![Demo, about 20 seconds: the Scan button is pressed on the scanner; Onyxscan's small window shows "Scanning", then "Preparing pages", then the invoice's two pages cut to the paper and turned upright, its two blank backs left out; the file is named and saved as a PDF, and a PDF viewer finds a word in it](docs/media/demo.webp)

- **Scan button on the panel** or scanning from the PC; after the button, a small window asks only
  for the name (or saves right away, or opens the main window, as you choose).
- **Profiles**: named sets of folder, file name, resolution (150/200/300/600 dpi), colour, grey,
  black and white or automatic, both sides or front only, PDF or JPEG. Automatic decides page by
  page: colour where there is colour, plain text as small black and white (CCITT G4 in the PDF).
  A file size per profile (like ScanSnap Home's compression level) and **high compression** for
  text pages (sharp text over a small background, a colour letter page about a tenth of the size).
  Choose one at the bottom of the main window; the Scan
  button uses the one chosen last. **Take over your ScanSnap Home profiles** with one click
  (read only; you see what differs before taking them over).
- **File names from the document**: `{docdate} {sender} {type}` gives names like
  `2026-12-08 Musterwerke GmbH Rechnung`, read from the first page on your PC (also `{subject}`;
  in German `{dokdatum}`, `{absender}`, `{typ}`, `{betreff}`; for receipts `{amount}` and
  `{shop}`, `{betrag}` and `{haendler}`).
- **Receipts and business cards**: a profile can add each receipt to a list (`belege.csv` /
  `receipts.csv`: date, shop, total, VAT, payment, fuel) and save each business card as a vCard
  (`.vcf`) next to the file, read on your PC.
- **Clean pages**: cut to the paper with a little margin, straightened, turned upright by reading
  the text, blank back sides left out.
- **Searchable PDFs**: text recognition runs locally (Windows' built-in OCR, Tesseract on Linux);
  the text can be searched and copied, in any script (ł, ő, Cyrillic, Greek …).
- **PDF/A or password**: PDFs are PDF/A-2u for archiving; a profile can save them with a password
  instead (AES-256, kept in the system's password store).
- **Paperless-ngx**: a profile sends its PDFs to Paperless-ngx over its API (with correspondent,
  document type and tags), into its folder, or both; when sending fails the PDF stays in the
  folder. The token is kept in the system's password store. A folder that is Paperless's consume
  folder works too.
- **Several documents in one go**: a profile can split a stack into several PDFs, at separator
  sheets (a blank sheet, or the printable [separator sheet](docs/separator-sheet.pdf) with its QR
  code, which can also name the next document), after every sheet, or every few pages.
- **Check the pages** before saving: reorder, turn, delete, undo.
- **Scanner details**: model, firmware and the sheets scanned in total in the settings, with how far
  the roller set is along (change at 200,000 sheets) and a quiet reminder in the main window from
  190,000 on.
- **Quiet in the background**: starts with Windows in the notification area and needs a few MB
  there; reconnects on its own about two seconds after the scanner wakes up.
- **Updates**: looks for new versions once a day (can be turned off), installs only on your click,
  signed, silently, and keeps your settings.
- English and German, following the system language.

## Download and install

Get the newest version from the [Releases](https://github.com/Ariazonaa/onyxscan/releases) page.

- **Windows 10/11**: `Onyxscan_<version>_x64-setup.exe`. Installs for your user only, no admin
  rights needed. Onyxscan needs Microsoft WebView2 (part of Windows 11 and almost every Windows 10);
  if it is missing, the installer asks before downloading it from Microsoft.
- **Linux**: `.deb` (Debian, Ubuntu), `.rpm` (Fedora, openSUSE) or the AppImage (any distribution).
  See [ScanSnap iX1600 on Linux](#scansnap-ix1600-on-linux) below.

### "Windows protected your PC" (SmartScreen)

Onyxscan is free and open source, and its installer is not signed with a paid code-signing
certificate. Windows SmartScreen may therefore warn when you start the downloaded installer. To
install anyway, click **More info**, then **Run anyway**. The installer and every update are
built on GitHub from this repository; updates are additionally signed, and Onyxscan refuses an
update whose signature does not match.

### Going back to an older version

Updates never touch your settings, and before each update Onyxscan copies its files
(`settings.json`, `identity.json`, `scanner.json`) to `backups/vor-update-<time>-<version>/` in its
folder (`%APPDATA%\Onyxscan` on Windows, `~/.config/onyxscan` on Linux). To go back:

1. Download the older installer or package from the
   [Releases](https://github.com/Ariazonaa/onyxscan/releases) page and install it over the current
   one (on Windows, start it normally; it asks what to do with the newer version).
2. If the older version should also have the older settings, quit Onyxscan and copy the files from
   the newest `backups/vor-update-…` folder back into the Onyxscan folder.

Settings are read value by value: an older version keeps everything it understands, and what a
newer version stored survives when the older one saves.

## First use

1. Install and start Onyxscan. It finds the scanner in your Wi-Fi (or enter its address).
2. Click **Pair with the scanner**. Onyxscan adds itself as the user **Onyxscan** on the scanner;
   existing users and their profiles are never changed, and the scanner's user list is backed up
   first.
3. On the scanner's touch panel, tap the user name at the top and choose **Onyxscan**.

That's it. To use ScanSnap Home again, choose your previous user on the panel. Only one program can
talk to the scanner at a time: while Onyxscan is selected, ScanSnap Home cannot connect, and the
other way round.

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
Pages are turned upright with [Tesseract](https://github.com/tesseract-ocr/tesseract), called as
the `tesseract` program. The `.deb` and `.rpm` recommend it, so apt and dnf install it along with
the app. With the AppImage, install it from your distribution, e.g. Arch:
`pacman -S tesseract tesseract-data-deu tesseract-data-eng`. Without Tesseract, pages are simply
not turned automatically and PDFs have no text layer. Updates of the `.deb` and `.rpm` ask for
your password (system package); the AppImage updates itself.

## Command line

For scripts and for working on the protocol there is also the `onyxscan` command (built from
`tools/onyxscan-cli`):

```
onyxscan pair                 # add Onyxscan as a user on the scanner (see "First use")
onyxscan scan                 # once, started from the PC (color, 300 dpi, both sides)
onyxscan listen               # wait for the Scan button on the panel, scan, repeat (Ctrl+C ends)
onyxscan status               # paper loaded? button pressed?
onyxscan info                 # model, firmware and page counters (never the serial number)
onyxscan find                 # search the network for scanners
onyxscan find --all           # every reply of any ScanSnap model, redacted, to report a new model
onyxscan users                # users and profiles on the scanner (read only)
onyxscan capture analyse <file.pcapng>          # summary of a packet capture (needs no scanner)
onyxscan capture redact <in.pcapng> <out.pcapng> # copy without private data, to post in an issue
```

Options for `scan` and `listen`: `--dpi 150|200|300|600`, `--front-only`, `--gray` (the scanner
sends color, the PC converts). Common options go **before** the command, e.g.
`onyxscan --ip 192.0.2.41 scan`: `--out <dir>`, `--identity <file>`, `--ip <address>`. Exit codes:
0 ok, 2 no paper, 3 scanner not found, not reachable, busy or Onyxscan not selected, 4 other errors,
130 cancelled with Ctrl+C.

## Headless (Raspberry Pi, NAS, Docker)

`onyxscan-service` (built from `tools/onyxscan-service`) runs Onyxscan without a window on Linux
(x86_64 and ARM64), so the Scan button works with no PC switched on: each scan is prepared like in
the app and saved right away with the profile chosen on the panel, into the profile's folder (a
mounted network share works) or to Paperless-ngx. It reconnects on its own, logs to standard output
(the journal, `docker logs`) with the same redacted log as the app, and a stop lets a running scan
finish first. A scan that cannot be saved where its profile says goes into `unsaved` in the
configuration folder.

```
onyxscan-service --config /var/lib/onyxscan import backup.json --folder /srv/scans
onyxscan-service --config /var/lib/onyxscan pair     # then choose "Onyxscan" on the panel, pair again
onyxscan-service --config /var/lib/onyxscan check    # settings, profiles, secrets; no scanner needed
onyxscan-service --config /var/lib/onyxscan run      # the service itself
```

- **Settings**: `import` takes them from a backup of the desktop app (*Back up* in its settings);
  `--folder` puts every profile's scans into one folder of this machine, `--with-identity` takes
  the app's pairing too (then use only one of the two with the scanner). Or write `settings.json`
  by hand: `{"folder": "/srv/scans", "language": "de"}` is enough for the four standard profiles.
- **Secrets** (Paperless-ngx token, PDF password) never go into `settings.json`: put them into
  `secrets.json` next to it, readable by its owner only (`chmod 600`, the service refuses it
  otherwise), or into the environment as `ONYXSCAN_PAPERLESS_TOKEN` and `ONYXSCAN_PDF_PASSWORD`.
  A profile's own entry (by name) wins over the environment, which wins over the file's value for
  all profiles:

  ```json
  { "paperless_token": "...", "profiles": { "Invoices": { "paperless_token": "..." } } }
  ```
- **systemd**: [`packaging/linux/onyxscan.service`](packaging/linux/onyxscan.service) runs it as
  its own user with `/var/lib/onyxscan` as the configuration folder (install steps at its top).
- **Docker**: [`packaging/docker/Dockerfile`](packaging/docker/Dockerfile) builds a small image with
  Tesseract (German, English), running as a non-root user (uid 10001), volumes `/config` and
  `/scans`. It needs the host's network (`--network host`): the scanner is found by a UDP
  broadcast and is told the machine's address.

Without `--ip` the service searches the network and remembers the address it found. Exit code 2
means the configuration is wrong (the message says what); systemd does not restart it then. More
in the [guide](https://ariazonaa.github.io/onyxscan/guide.html#headless).

### Scan from phone, Mac and Linux (AirScan/eSCL)

The service also offers the scanner on the local network as an **AirScan (eSCL) scanner**, so
devices without ScanSnap software scan through Onyxscan: macOS Image Capture and Preview
(*Import from scanner*), Linux with SANE's `airscan` backend (`sane-airscan`: `scanimage -L`,
Simple Scan, Skanlite, NAPS2), phones and tablets with an eSCL scan app (on Android Mopria Scan),
and Windows 11 (*Add device* in *Printers & scanners*, best effort). They find it by multicast DNS
(`_uscan._tcp`) under the name "ScanSnap iX1600 (Onyxscan)".

- The feeder single or double sided, 150 / 200 / 300 / 600 dpi, colour, grey or black and white,
  JPEG (one per page) or PDF (one for the stack, searchable where Tesseract is installed). Pages are
  cut to the paper and turned upright as in the app; empty back sides of a double-sided scan stay
  out. Nothing is saved on the service's machine. SANE puts each page into the scan area chosen
  (by default the largest, 216 x 360 mm): choose the paper size in the scan program, such as
  `scanimage -x 210 -y 297` for A4.
- One host at a time: while any scan runs (from the button, AirScan or another computer holding
  the scanner) a new AirScan job is refused with "busy", and the Scan button waits while an
  AirScan job scans.
- **No password**: eSCL has none. Anyone on the local network can scan (with paper in the feeder)
  and fetch that scan. Nothing else is reachable: no saved files, no settings. Connections from
  outside the local network are refused, as are requests from web pages.
- Options (also as environment variables): `--escl off` (`ONYXSCAN_ESCL=off`) switches it off;
  `--escl-port` (default 8080, or a free port when 8080 is taken), `--escl-bind <address>` (only
  that address, e.g. the LAN side of a machine with several networks), `--escl-name <name>`,
  `--escl-any-source` (let in clients outside the local network, e.g. over a VPN). The UUID
  clients know the scanner by is kept in `escl.json` in the configuration folder.
- Multicast DNS needs the host's network in Docker (`--network host`, needed anyway); open TCP
  8080 and UDP 5353 in a firewall on the machine. Avahi on the same machine does not get in the
  way.

## Scripts and Home Assistant

Both the desktop app (*Settings > Automation*, off by default) and the service can tell scripts and
Home Assistant what the scanner does, scan with a profile when asked, and say when a scan is saved.
Only names, page counts, times and profiles go out, never a document's text or a file's content.

- **Local API** on `127.0.0.1:8765` with a bearer token (the app shows it once; the service writes
  it as `api_token` into `secrets.json` at its first start with `ONYXSCAN_API=on`, or takes
  `ONYXSCAN_API_TOKEN`). Requests from web pages (with an `Origin` header) are refused.

  ```
  curl -H "Authorization: Bearer $TOKEN" http://127.0.0.1:8765/api/v1/status
  curl -H "Authorization: Bearer $TOKEN" -d '{"profile": "Documents"}' http://127.0.0.1:8765/api/v1/scan
  curl -N -H "Authorization: Bearer $TOKEN" http://127.0.0.1:8765/api/v1/events
  ```

  `GET /api/v1/status`, `/profiles`, `/recent`; `POST /api/v1/scan` scans and saves with the profile
  (as the Scan button does) and answers with the files once they are saved; `/events` streams
  `scan_started`, `page`, `saved`, `scan_failed` and `scan_finished` as server-sent events. On the
  service's machine `onyxscan-service scan --profile Documents` and `onyxscan-service status` do
  the same from a shell script or a cron job. The desktop app has the API only (no command line).
- **MQTT with Home Assistant discovery** (`ONYXSCAN_MQTT=mqtt://broker:1883` or `mqtts://` for TLS,
  `ONYXSCAN_MQTT_USER`, `ONYXSCAN_MQTT_PASSWORD` or `mqtt_password` in `secrets.json`): a device
  *Onyxscan* with *Scanning*, *Paper in the feeder*, *Connected*, *Last saved*, an event entity
  (`scan_saved`, `scan_failed`) and a button per profile ("Scan: Documents") that scans with it.
  The state topic also carries `pages_total`, the pages scanned since the scanner was new.
  Topics are `onyxscan/<id>/...` with the start of the installation's UUID, never a serial number;
  `onyxscan/<id>/availability` turns `offline` when Onyxscan stops or goes away (last will).

An automation that notifies when a scan is saved, and more, is in the
[guide](https://ariazonaa.github.io/onyxscan/guide.html#automation).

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

## Roadmap

Where Onyxscan is heading, to be the best scan app for ScanSnap owners on Windows, Linux, macOS and
the phone, is in [docs/roadmap.md](docs/roadmap.md).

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
