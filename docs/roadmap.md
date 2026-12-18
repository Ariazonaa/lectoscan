# Onyxscan roadmap

## Vision

**The best scan app for ScanSnap owners** — on Windows, Linux, macOS and the phone. Free and open
source. Scan with the button on the scanner and get a finished, searchable, straight, well-named
PDF exactly where you want it, without an account, a cloud or a background library.

Other scanners (eSCL network devices, USB, WIA, SANE) come later as a bonus; the ScanSnap
experience comes first.

What wins users (from `docs/research-user-voice.md`, `docs/research-competitors.md`): not "more
features than ScanSnap Home", but **control and longevity** — old models working again, Linux,
a straight path to the NAS or Paperless-ngx, no account, and software that just keeps working —
the connection heals itself and updates never break anything. Many miss the old ScanSnap Manager:
a small tray tool that only asked where to save the file.

## Principles

1. **Local only.** Scans and text never leave the user's machine unless the user chose a
   destination. No account, no cloud, no telemetry. OCR runs locally.
2. **Plain files.** Onyxscan writes PDFs into folders. No library database to migrate or lose.
3. **Reliable before clever.** The connection heals after sleep, standby and router restarts;
   errors are honest and say what to do. Never lose a scanned page.
4. **Small and fast.** A few MB, starts instantly, no admin rights, quiet updates.
5. **Updates never break a working setup.** Settings and identity carry over, nothing changes
   behind the user's back, a broken update can be rolled back. (After "old models dropped" and
   Wi-Fi trouble, updates that broke working setups are the most common complaint.)
6. **Never cut into content.** Every automatic step (crop, rotate, drop blank pages) leaves the
   page alone when unsure, and the user can undo it.
7. **Tested on real hardware.** Scanner changes are tested on a real device before a release.
8. **Open and clean.** MIT OR Apache-2.0; facts from other projects, never their GPL code.
9. **One look.** The AMOLED design: true black, one blue accent.

## Not planned

A document library with database and sync, a ScanSnap/vendor account or cloud service, Office
conversion, an SDK for third-party apps. The PDFs carry a text layer; the system search finds them.

## Milestones

The milestones group the work by theme and impact, they are not a strict sequence and not version
numbers: features land in whichever release they are ready for, and releases simply count up
(0.1.0, 0.2.0, …). Version 1.0 comes with "Stable". Detailed tasks are tracked as GitHub issues and
milestones.

Only a few things really depend on each other: the public repository comes before the updater
and package managers; the backend interface comes before other scanner models; new models need
captures or test devices from their owners; macOS needs a Mac and an Apple developer account;
the phone apps need store accounts.

### Daily driver (now)

The owner uses Onyxscan every day instead of ScanSnap Home.

- Install on the owner's PC, take over the identity, autostart; work through the real-device test
  list (sleep, router restart, long stacks, receipts, NAS offline).
- Self-healing connection after scanner standby, PC sleep and Wi-Fi drops; honest status and a
  "save diagnostics" button (no identity or addresses inside).
- English user interface: done (one JSON language file per language in
  `crates/onyxscan-app/locales/`, shared by Rust and the windows), German stays.
- Quick wins: Tesseract gets the real DPI; missing Windows OCR language packs are shown.

### Public release

Onyxscan on GitHub, installable and updatable by anyone.

- New public repository without the private history; release pipeline on GitHub Actions
  (Windows, Linux), SBOM, `cargo-deny`, signed updates via the Tauri updater and GitHub Releases.
- Windows code signing is optional and may never come: until then the README explains the SmartScreen
  warning for unsigned software and how to install anyway.
- Distribution: winget, AUR, Flathub; later the Microsoft Store.
- PDF/A-2b (validated with veraPDF in CI): done, with a PDF with a password (AES-256) as the
  alternative per profile; redaction tool for captures; issue labels.

### More ScanSnaps

The biggest switching reason: "my ScanSnap works again over Wi-Fi, with the button".

- Backend interface (the iX1600 becomes one backend of several).
- Discovery speaks all three ScanSnap dialects (`ssNR`, `VENS`, `V2ss`); a small tool lets owners
  report their model without a capture.
- iX1500 (same `ssNR` dialect), iX1300 (`VENS`, well documented), then iX500 and iX100 with
  captures from owners; iX2500 once its dialect is known.

### Button to archive

From the scanner's button straight into the archive, also without a PC running a window.

- Headless service mode for a Raspberry Pi, NAS or container (Linux) with the button working.
- Destinations: Paperless-ngx upload with metadata (done after 0.1.0), WebDAV/Nextcloud, SMB folders with atomic
  writes; several destinations per profile; notifications (ntfy, Pushover).
- Several own profiles on the scanner's touch panel (icon, colour), separator sheets (blank page,
  QR, Paperless PATCHT/ASN).
- Offer the iX1600 to the network as an eSCL scanner, so phones, Macs and Linux machines scan
  through Onyxscan without any vendor software (scansnack already offers such an AirScan bridge
  for the iX1500/iX500; ScanSnap Home cannot).
- Scanner information and wear counters (roller set), power settings (needs captures).

### Smart and small

The clever parts of ScanSnap Home, without its weight.

- File names from the content (document date + title), document type detection (document,
  receipt, business card, photo) with own folder and settings per type.
- Receipts to CSV, business cards to vCard.
- Image: background whitening and bleed-through removal, automatic colour/grey/B&W per page,
  1-bit B&W (CCITT G4), deskew by text lines, punch-hole removal.
- Smaller colour PDFs with MRC; Unicode text layer; more OCR languages; double-feed detection.
- Page editing: insert, merge two pages (folded A3), manual crop and deskew.

### macOS

- Tauri build for macOS (needs a Mac for building and testing), Apple Vision OCR, notarisation
  (Apple Developer Program), Homebrew cask.

### Phone

- A companion app (Tauri mobile, iOS and Android): start a scan, get the PDF on the phone —
  either directly from the scanner or through the service/eSCL bridge ("Button to archive").

### Other scanners (bonus)

- eSCL/AirScan client (most network multifunction devices), iX1600 and other ScanSnaps over USB,
  WIA on Windows, SANE on Linux, later fi-series and vendor button protocols.

### Stable (1.0)

- Golden-image and OCR-accuracy test corpus, fuzzed protocol parsers, performance budgets,
  keyboard and screen-reader pass, several community translations, three months without a
  critical bug.

## Research behind this roadmap

- `docs/research-user-voice.md` — what ScanSnap users hate and wish for
- `docs/research-competitors.md` — 18 products compared, best-in-class ideas
- `docs/research-technical.md` — image, OCR, PDF/A, distribution, quality engineering
- `docs/scansnap-home-features.md` — 141 features of ScanSnap Home
- `docs/scanners-scansnap-wifi.md`, `docs/scanners-usb.md`, `docs/scanners-other-brands.md`
