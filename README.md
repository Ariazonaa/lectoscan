# Onyxscan

Scan with a **ScanSnap iX1600** over Wi-Fi — without ScanSnap Home, without an account, without a
cloud. On Windows and Linux.

Onyxscan registers as its own user on the scanner. Press the **Scan button on the touch panel**
and the pages arrive on your PC: cropped to the paper, turned the right way up, blank backs left
out, saved as a searchable PDF (or as JPEG images) in the folder of the profile you chose.

![Onyxscan's main window: a scanned two-page invoice, cut to the paper and straightened, its blank back sides marked as left out; the profiles at the bottom, file name, folder and Save as PDF on the right](docs/screenshots/main-de.png)

| | |
| --- | --- |
| <img src="docs/screenshots/main-en.png" width="420" alt="The main window in English: an invoice, a receipt and a business card scanned in one go, the business card cut out straight"> | <img src="docs/screenshots/quick-de.png" width="230" alt="The small window after pressing the Scan button on the scanner: a scanned receipt, its file name and Save"> |
| <img src="docs/screenshots/settings-de.png" width="420" alt="Settings: scanner address, what the Scan button does, the list of profiles and whether they show on the scanner's panel"> | <img src="docs/screenshots/profile-editor-de.png" width="420" alt="Editing a profile: name, folder, file name with placeholders from the document's text, icon on the panel, resolution, colour mode, sides, format, splitting into documents and PDF protection"> |
| <img src="docs/screenshots/import-de.png" width="420" alt="Taking over ScanSnap Home's profiles: what was found and where Onyxscan differs"> | <img src="docs/screenshots/quick-scanning-de.png" width="230" alt="The small window right after pressing the Scan button on the scanner, while the paper is still being fed"> |

Screenshots and the demo below with made-up pages and profiles; the screenshots mostly show the
German interface (all of them in English: `docs/screenshots/*-en.png`), the demo the English one.
How they are made: `tools/app-test/README.md`.

Website: [ariazonaa.github.io/onyxscan](https://ariazonaa.github.io/onyxscan/)

## What it does

![Demo, about 20 seconds: the Scan button is pressed on the scanner; Onyxscan's small window shows "Scanning", then "Preparing pages", then the invoice's two pages cut to the paper and turned upright, its two blank backs left out; the file is named and saved as a PDF, and a PDF viewer finds a word in it](docs/media/demo.webp)

- **Scan button on the panel** or scanning from the PC; after the button, a small window asks only
  for the name (or saves right away, or opens the main window — your choice).
- **Profiles**: named sets of folder, file name, resolution (150/200/300/600 dpi), colour, grey,
  black and white or automatic, both sides or front only, PDF or JPEG. Automatic decides page by
  page: colour where there is colour, plain text as small black and white (CCITT G4 in the PDF). Choose one at the bottom of the main window; the Scan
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
  See [Linux](#linux) below.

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
| ScanSnap iX1500 | Planned; very similar protocol |
| ScanSnap iX1300, iX500, iX100, iX2500 | Planned; need captures or a test device |
| USB-only models (iX1400, iX2400, S1300i, S1100i, SV600) | Later, with a USB transport |

Details for every model: [docs/scanners-scansnap-wifi.md](docs/scanners-scansnap-wifi.md).
The website's model list (`site/models.json`) must say the same; a test compares the two.

**Do you own one of the planned models?** You can make it work: a short network capture of
ScanSnap Home scanning one page is enough to start. Open a
[scanner support issue](https://github.com/Ariazonaa/onyxscan/issues/new?template=scanner.yml);
it explains how to record the capture and how to share it safely (in the issue with identifiers
removed, or privately by e-mail). See [CONTRIBUTING.md](CONTRIBUTING.md).

## Linux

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
- `crates/onyxscan-app`: settings, profiles, saving, updates, languages — everything without a window
- `apps/onyxscan`: the desktop app (Tauri 2)
- `tools/onyxscan-cli`: the `onyxscan` command, including `onyxscan capture analyse` and `redact` for packet captures; `tools/capture`: recording captures on Windows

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
